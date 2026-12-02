use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

type SetupResult<T> = Result<T, Box<dyn std::error::Error>>;

struct Settings {
    transport: &'static str,
    modelm8_url: Option<String>,
    backend_url: Option<String>,
    api_key: Option<String>,
    model: String,
    token: String,
}

fn dotenv_value(value: &str) -> String {
    let mut result = String::from("\"");
    for c in value.chars() {
        if matches!(c, '\\' | '"' | '$') {
            result.push('\\');
        }
        result.push(c);
    }
    result.push('"');
    result
}

fn render(settings: &Settings) -> String {
    let mut text = format!(
        "AGENT_TOKEN={}\nMODELM8_TRANSPORT={}\nOLLAMA_MODEL={}\n",
        dotenv_value(&settings.token),
        settings.transport,
        dotenv_value(&settings.model)
    );
    if let (Some(url), Some(key)) = (&settings.backend_url, &settings.api_key) {
        text.push_str(&format!(
            "TWO_C8_BASE_URL={}\nTWO_C8_API_KEY={}\n",
            dotenv_value(url),
            dotenv_value(key)
        ));
    }
    if let Some(url) = &settings.modelm8_url {
        text.push_str(&format!("MODELM8_URL={}\n", dotenv_value(url)));
    }
    text
}

fn valid_text(value: &str) -> bool {
    !value.is_empty() && !value.chars().any(char::is_control)
}

fn prompt(label: &str, default: &str) -> SetupResult<String> {
    print!("{label} [{default}]: ");
    io::stdout().flush()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return Err("input ended; no configuration was written".into());
    }
    let value = line.trim();
    let value = if value.is_empty() { default } else { value };
    if !valid_text(value) {
        return Err(format!("invalid value for {label}; no configuration was written").into());
    }
    Ok(value.to_owned())
}

fn valid_url(value: &str) -> bool {
    reqwest::Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

#[cfg(unix)]
fn read_secret() -> SetupResult<String> {
    use std::os::fd::AsRawFd;

    extern "C" fn interrupt(_: libc::c_int) {}
    struct SignalGuard(libc::sigaction);
    impl Drop for SignalGuard {
        fn drop(&mut self) {
            unsafe { libc::sigaction(libc::SIGINT, &self.0, std::ptr::null_mut()) };
        }
    }
    struct EchoGuard {
        tty: std::fs::File,
        original: libc::termios,
    }
    impl Drop for EchoGuard {
        fn drop(&mut self) {
            unsafe { libc::tcsetattr(self.tty.as_raw_fd(), libc::TCSANOW, &self.original) };
        }
    }

    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")?;
    // rpassword raises SIGINT on Ctrl-C; defer termination so both terminal guards can restore.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = interrupt as *const () as usize;
    unsafe { libc::sigemptyset(&mut action.sa_mask) };
    let mut previous = std::mem::MaybeUninit::<libc::sigaction>::uninit();
    if unsafe { libc::sigaction(libc::SIGINT, &action, previous.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    let _signal_guard = SignalGuard(unsafe { previous.assume_init() });
    let mut original = std::mem::MaybeUninit::<libc::termios>::uninit();
    if unsafe { libc::tcgetattr(tty.as_raw_fd(), original.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    let original = unsafe { original.assume_init() };
    let mut hidden = original;
    hidden.c_lflag &= !libc::ECHO;
    if unsafe { libc::tcsetattr(tty.as_raw_fd(), libc::TCSANOW, &hidden) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    let _guard = EchoGuard { tty, original };
    Ok(rpassword::prompt_password("2c8 API key (hidden): ")?)
}

/// Reads the key without echo. `rpassword` turns echo off on the console input; if Ctrl+C
/// ends the process while it is off, the console would stay silent for the user's next
/// program. A console control handler puts the original mode back before the default
/// handler ends the process, and the guard does the same on every other way out.
#[cfg(windows)]
fn read_secret() -> SetupResult<String> {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleCtrlHandler, SetConsoleMode,
    };

    static SAVED_MODE: AtomicU32 = AtomicU32::new(0);
    static SAVED: AtomicBool = AtomicBool::new(false);

    fn restore(input: HANDLE) {
        if SAVED.load(Ordering::SeqCst) {
            // SAFETY: `input` is the process's console input handle.
            unsafe { SetConsoleMode(input, SAVED_MODE.load(Ordering::SeqCst)) };
        }
    }

    // Runs on a thread of its own; returning FALSE lets the default handler end the process.
    unsafe extern "system" fn on_control(_: u32) -> i32 {
        // SAFETY: querying the standard input handle has no preconditions.
        restore(unsafe { GetStdHandle(STD_INPUT_HANDLE) });
        0
    }

    struct ConsoleGuard(HANDLE);
    impl Drop for ConsoleGuard {
        fn drop(&mut self) {
            // SAFETY: removes the handler added below and restores the saved mode.
            unsafe { SetConsoleCtrlHandler(Some(on_control), 0) };
            restore(self.0);
            SAVED.store(false, Ordering::SeqCst);
        }
    }

    // SAFETY: plain Win32 calls on the console input handle of this process.
    let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    let mut mode = 0u32;
    if unsafe { GetConsoleMode(input, &mut mode) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    SAVED_MODE.store(mode, Ordering::SeqCst);
    SAVED.store(true, Ordering::SeqCst);
    if unsafe { SetConsoleCtrlHandler(Some(on_control), 1) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let _guard = ConsoleGuard(input);
    Ok(rpassword::prompt_password("2c8 API key (hidden): ")?)
}

#[cfg(unix)]
fn create_config_dir(parent: &Path) -> SetupResult<()> {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(parent).map_err(|e| {
        format!(
            "cannot create configuration directory {}: {e}",
            parent.display()
        )
    })?;
    Ok(())
}

#[cfg(not(unix))]
fn create_config_dir(parent: &Path) -> SetupResult<()> {
    use crate::platform::private_fs::{create_parents, private_dir};
    create_parents(parent)
        .and_then(|()| private_dir(parent))
        .map_err(|e| {
            format!(
                "cannot create configuration directory {}: {e}",
                parent.display()
            )
        })?;
    Ok(())
}

#[cfg(unix)]
fn create_config_file(path: &Path) -> Result<std::fs::File, String> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn create_config_file(path: &Path) -> Result<std::fs::File, String> {
    crate::platform::private_fs::create_new_private(path)
}

fn write_config(path: &Path, contents: &str) -> SetupResult<()> {
    let parent = path.parent().ok_or("invalid configuration path")?;
    create_config_dir(parent)?;
    let mut file = create_config_file(path).map_err(|e| {
        format!(
            "cannot create {} (existing files are never replaced): {e}",
            path.display()
        )
    })?;
    if let Err(error) = file
        .write_all(contents.as_bytes())
        .and_then(|_| file.sync_all())
    {
        drop(file);
        let cleanup = std::fs::remove_file(path);
        return Err(format!(
            "cannot write {}: {error}{}",
            path.display(),
            cleanup
                .err()
                .map(|e| format!("; remove the incomplete file manually: {e}"))
                .unwrap_or_default()
        )
        .into());
    }
    Ok(())
}

fn warn_precedence(config_dir: &Path) -> SetupResult<()> {
    let cwd = std::env::current_dir()?;
    let exe = std::env::current_exe()?;
    let paths = crate::config::dotenv_paths(
        &cwd,
        &exe,
        Path::new(env!("CARGO_MANIFEST_DIR")),
        Some(config_dir),
    );
    for path in paths
        .into_iter()
        .filter(|path| path != &config_dir.join(".env"))
    {
        match std::fs::symlink_metadata(&path) {
            Ok(_) => eprintln!(
                "Warning: {} has higher priority than the new configuration; files are not merged.",
                path.display()
            ),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("cannot inspect {}: {error}", path.display()).into()),
        }
    }
    eprintln!("Existing environment variables also take precedence.");
    Ok(())
}

pub fn run() -> SetupResult<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("setup requires an interactive terminal; no configuration was written".into());
    }
    let config_dir = crate::paths::user_directories().config.ok_or(
        "cannot locate user configuration directory; check HOME or the OS configuration directory",
    )?;
    let path: PathBuf = config_dir.join(".env");
    match std::fs::symlink_metadata(&path) {
        Ok(_) => {
            return Err(format!(
                "{} already exists; it will not be overwritten",
                path.display()
            )
            .into());
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("cannot inspect {}: {error}", path.display()).into()),
    }
    warn_precedence(&config_dir)?;
    println!("Create {} (Ctrl-C to cancel).", path.display());
    println!("Choose modelM8: 1 = bundled distribution, 2 = existing HTTP server.");
    let choice = prompt("Choice", "1")?;
    let (transport, modelm8_url, backend_url, api_key) = match choice.as_str() {
        "1" => {
            let exe = std::env::current_exe()?;
            let (_, launcher) = crate::compatibility::bundled_paths(&exe)?;
            if !launcher.is_file() {
                return Err(format!(
                    "bundled modelM8 launcher not found at {}; use a distribution or choose HTTP",
                    launcher.display()
                )
                .into());
            }
            let url = prompt("2c8 backend URL", "https://example.com/mt-backend")?;
            if !valid_url(&url) || url == "https://example.com/mt-backend" {
                return Err(
                    "enter a valid 2c8 backend HTTP(S) URL without credentials, query or fragment"
                        .into(),
                );
            }
            if !url.starts_with("https://") {
                eprintln!(
                    "Warning: HTTP sends the API key without TLS. Use HTTPS unless the connection is trusted."
                );
            }
            let key = read_secret()?;
            if !valid_text(&key) {
                return Err("API key must be nonempty and contain no control characters".into());
            }
            ("bundled", None, Some(url), Some(key))
        }
        "2" => {
            let url = prompt("modelM8 HTTP URL", "http://127.0.0.1:3028/mcp")?;
            if !valid_url(&url) {
                return Err(
                    "enter a valid modelM8 HTTP(S) URL without credentials, query or fragment"
                        .into(),
                );
            }
            ("http", Some(url), None, None)
        }
        _ => return Err("choose 1 or 2; no configuration was written".into()),
    };
    let model = prompt(
        "Ollama model",
        crate::config::default_ollama_model(std::env::consts::OS, std::env::consts::ARCH),
    )?;
    let settings = Settings {
        transport,
        modelm8_url,
        backend_url,
        api_key,
        model,
        token: format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        ),
    };
    write_config(&path, &render(&settings))?;
    println!("Configuration created at {}.", path.display());
    println!("Set the client/plugin token to AGENT_TOKEN from that file; keep it private.");
    println!("Start the agent without arguments. Ollama and the chosen model must be installed.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip_without_interpolation() {
        let settings = Settings {
            transport: "bundled",
            modelm8_url: None,
            backend_url: Some("https://example.org/backend".into()),
            api_key: Some("a$HOME'\"\\# b".into()),
            model: "model:tag".into(),
            token: "secret".into(),
        };
        let values: std::collections::HashMap<_, _> =
            dotenvy::from_read_iter(render(&settings).as_bytes())
                .collect::<Result<_, _>>()
                .unwrap();
        assert_eq!(values["TWO_C8_API_KEY"], settings.api_key.unwrap());
        assert_eq!(values["AGENT_TOKEN"], "secret");
        assert_eq!(values["OLLAMA_MODEL"], "model:tag");
    }

    #[test]
    fn rejects_invalid_urls_and_control_characters() {
        assert!(valid_url("https://example.org/mt-backend"));
        for value in [
            "ftp://host",
            "https://user:pass@host",
            "https://host/?key=secret",
            "x",
        ] {
            assert!(!valid_url(value));
        }
        assert!(!valid_text(""));
        assert!(!valid_text("key\nother"));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "W-A: needs the Windows private_fs; unrun until track A lands"]
    fn private_creation_and_no_overwrite_windows() {
        use crate::platform::private_fs::{existing_private_dir, is_private_file};
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("setup-test-{}", uuid::Uuid::new_v4()));
        let dir = root.join("config");
        let path = dir.join(".env");
        write_config(&path, "original").unwrap();
        assert!(existing_private_dir(&dir).unwrap());
        assert!(is_private_file(&std::fs::File::open(&path).unwrap()));
        assert!(write_config(&path, "replacement").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn private_creation_and_no_overwrite() {
        use std::os::unix::fs::PermissionsExt;
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("setup-test-{}", uuid::Uuid::new_v4()));
        let dir = root.join("config");
        let path = dir.join(".env");
        write_config(&path, "original").unwrap();
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(write_config(&path, "replacement").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(root.join("missing"), &path).unwrap();
        assert!(write_config(&path, "replacement").is_err());
        assert!(!root.join("missing").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
