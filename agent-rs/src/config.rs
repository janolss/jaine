use std::env;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use thiserror::Error;

const DEFAULT_OLLAMA_TIMEOUT_MS: u64 = 900_000;
/// The MLX build of the model; only published for Apple silicon.
const MLX_OLLAMA_MODEL: &str = "gemma4:12b-mlx";
/// UNVERIFIED: a conservative non-MLX tag for every other host (Windows, Intel Macs). It could
/// not be checked against ollama.com from the build sandbox; a human must confirm that the
/// tag exists before a release (or pick another one here and in `.env.example`).
const PORTABLE_OLLAMA_MODEL: &str = "gemma3:12b";

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("Missing env {0}")]
    Missing(String),
    #[error("Invalid value for env {0}")]
    Invalid(String),
    #[error("Cannot locate configuration: {0}")]
    Location(#[source] std::io::Error),
    #[error("Cannot load {path}: {error}")]
    Dotenv { path: PathBuf, error: String },
    #[error("Cannot locate bundled modelM8: {0}")]
    BundledLayout(#[source] crate::compatibility::CompatibilityError),
    #[error("Cannot access bundled modelM8 launcher {path}: {source}")]
    BundledLauncher {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("Bundled modelM8 launcher is not a file: {0}")]
    BundledNotFile(PathBuf),
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Config {
    pub port: u16,
    pub agent_token: String,
    pub cors_origin: Option<axum::http::HeaderValue>,
    pub modelm8_url: String,
    pub modelm8_command: Option<PathBuf>,
    pub modelm8_process: Option<Arc<crate::mcp::StdioManager>>,
    pub mcp_timeout_ms: u64,
    pub ollama_base_url: String,
    pub ollama_model: String,
    pub ollama_timeout_ms: u64,
    pub use_llm: bool,
    pub max_tool_rounds: usize,
    pub source_grounded: bool,
    pub copilot: Option<crate::copilot::Config>,
    /// Sign-in state per provider, shared by the provider routes and the settings.
    pub logins: crate::simple_web::Logins,
}

fn load_dotenv() -> Result<(), ConfigError> {
    let cwd = env::current_dir().map_err(ConfigError::Location)?;
    let exe = env::current_exe().map_err(ConfigError::Location)?;
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let user_config = crate::paths::user_directories().config;
    load_dotenv_paths(dotenv_paths(
        &cwd,
        &exe,
        &manifest_dir,
        user_config.as_deref(),
    ))
}

pub(crate) fn dotenv_paths(
    cwd: &Path,
    exe: &Path,
    manifest_dir: &Path,
    user_config: Option<&Path>,
) -> Vec<PathBuf> {
    let mut paths = vec![cwd.join(".env")];
    if let Some(exe_dir) = exe.parent() {
        paths.push(exe_dir.join(".env"));
    }
    if exe.starts_with(manifest_dir) {
        paths.push(manifest_dir.join(".env"));
    }
    if let Some(config_dir) = user_config {
        paths.push(config_dir.join(".env"));
    }
    paths
}

fn load_dotenv_paths(paths: Vec<PathBuf>) -> Result<(), ConfigError> {
    for path in paths {
        match dotenvy::from_path(&path) {
            Ok(()) => return Ok(()),
            Err(err) if err.not_found() => continue,
            Err(err) => {
                let error = match err {
                    dotenvy::Error::LineParse(_, index) => {
                        format!("syntax error at character {index}")
                    }
                    dotenvy::Error::Io(err) => err.to_string(),
                    dotenvy::Error::EnvVar(_) => "invalid environment variable".to_string(),
                    _ => "invalid configuration".to_string(),
                };
                return Err(ConfigError::Dotenv { path, error });
            }
        }
    }
    Ok(())
}

fn required(name: &str, fallback: Option<&str>) -> Result<String, ConfigError> {
    let value = env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| fallback.map(str::to_string));
    value.ok_or(ConfigError::Missing(name.to_string()))
}

fn cors_origin(value: &str) -> Result<axum::http::HeaderValue, ConfigError> {
    let invalid = || ConfigError::Invalid("JAINE_CORS_ORIGIN".into());
    let url = reqwest::Url::parse(value).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.origin().ascii_serialization() != value
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    value.parse().map_err(|_| invalid())
}

pub fn persist_sessions_enabled() -> Result<bool, ()> {
    match env::var("JAINE_PERSIST_SESSIONS").as_deref() {
        Err(env::VarError::NotPresent) | Ok("false") => Ok(false),
        Ok("true") => Ok(true),
        _ => Err(()),
    }
}

pub fn extended_session_history_enabled() -> Result<bool, ConfigError> {
    let enabled = match env::var("JAINE_EXTENDED_SESSION_HISTORY").as_deref() {
        Err(env::VarError::NotPresent) | Ok("false") => false,
        Ok("true") => true,
        _ => {
            return Err(ConfigError::Invalid(
                "JAINE_EXTENDED_SESSION_HISTORY".into(),
            ));
        }
    };
    if enabled
        && !persist_sessions_enabled()
            .map_err(|_| ConfigError::Invalid("JAINE_PERSIST_SESSIONS".into()))?
    {
        return Err(ConfigError::Invalid(
            "JAINE_EXTENDED_SESSION_HISTORY requires JAINE_PERSIST_SESSIONS=true".into(),
        ));
    }
    Ok(enabled)
}

pub fn web_modelm8_key_enabled() -> Result<bool, ConfigError> {
    match env::var("JAINE_WEB_MODELM8_KEY").as_deref() {
        Err(env::VarError::NotPresent) | Ok("false") => Ok(false),
        Ok("true") => Ok(true),
        _ => Err(ConfigError::Invalid("JAINE_WEB_MODELM8_KEY".into())),
    }
}

pub(crate) fn safe_web_key_backend(value: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(value) else {
        return false;
    };
    let local = url
        .host_str()
        .and_then(|host| {
            host.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .ok()
        })
        .is_some_and(|ip| ip.is_loopback());
    (url.scheme() == "https" || url.scheme() == "http" && local)
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
}

fn validate_web_key_mode(
    transport: &str,
    token: &str,
    persist: bool,
    backend: &str,
) -> Result<(), ConfigError> {
    if transport != "bundled" {
        return Err(ConfigError::Invalid(
            "JAINE_WEB_MODELM8_KEY requires bundled transport".into(),
        ));
    }
    if token.trim().is_empty() || token == "dev-change-me" {
        return Err(ConfigError::Invalid(
            "JAINE_WEB_MODELM8_KEY requires a private agent token".into(),
        ));
    }
    if persist {
        return Err(ConfigError::Invalid(
            "JAINE_WEB_MODELM8_KEY requires session persistence disabled".into(),
        ));
    }
    if !safe_web_key_backend(backend) {
        return Err(ConfigError::Invalid(
            "TWO_C8_BASE_URL for JAINE_WEB_MODELM8_KEY".into(),
        ));
    }
    Ok(())
}

fn parse_u16(name: &str, fallback: &str) -> Result<u16, ConfigError> {
    let raw = env::var(name).unwrap_or_else(|_| fallback.to_string());
    raw.parse()
        .map_err(|_| ConfigError::Invalid(name.to_string()))
}

fn parse_u64(name: &str, fallback: &str) -> Result<u64, ConfigError> {
    let raw = env::var(name).unwrap_or_else(|_| fallback.to_string());
    raw.parse()
        .map_err(|_| ConfigError::Invalid(name.to_string()))
}

fn parse_usize(name: &str, fallback: &str) -> Result<usize, ConfigError> {
    let raw = env::var(name).unwrap_or_else(|_| fallback.to_string());
    raw.parse()
        .map_err(|_| ConfigError::Invalid(name.to_string()))
}

fn bundled_command(executable: &Path) -> Result<PathBuf, ConfigError> {
    let (_, command) =
        crate::compatibility::bundled_paths(executable).map_err(ConfigError::BundledLayout)?;
    let metadata = std::fs::metadata(&command).map_err(|source| ConfigError::BundledLauncher {
        path: command.clone(),
        source,
    })?;
    if !metadata.is_file() {
        return Err(ConfigError::BundledNotFile(command));
    }
    Ok(command)
}

pub fn valid_token(token: &str) -> bool {
    (1..=4096).contains(&token.len())
        && token != "dev-change-me"
        && token.bytes().all(|b| b.is_ascii_graphic())
}

#[test]
fn manual_tokens() {
    for value in ["", " ", "dev-change-me", "bad token"] {
        assert!(!valid_token(value));
    }
    assert!(valid_token("private-local-token"));
}

pub fn load() -> Result<Config, ConfigError> {
    load_dotenv()?;
    load_from_env()
}

/// One private Copilot directory per user, reused between starts so that saved
/// login data does not accumulate in a new directory for every start.
fn web_copilot_state(data: &Path) -> Result<PathBuf, String> {
    let state = data.join("copilot-web");
    data.parent()
        .ok_or_else(|| "invalid data directory".to_string())
        .and_then(crate::platform::private_fs::create_parents)
        .and_then(|()| crate::platform::private_fs::private_dir(data))
        .and_then(|()| crate::platform::private_fs::private_dir(&state))
        .map_err(|error| {
            format!(
                "Kunde inte förbereda Copilot-katalogen {}: {error}",
                state.display()
            )
        })?;
    Ok(state)
}

/// The Ollama model used when `OLLAMA_MODEL` is not set, for the given OS and architecture.
pub(crate) fn default_ollama_model(os: &str, arch: &str) -> &'static str {
    if os == "macos" && arch == "aarch64" {
        MLX_OLLAMA_MODEL
    } else {
        PORTABLE_OLLAMA_MODEL
    }
}

fn ollama_model() -> String {
    env::var("OLLAMA_MODEL")
        .unwrap_or_else(|_| default_ollama_model(env::consts::OS, env::consts::ARCH).to_string())
}

fn ollama_base_url(default: &str) -> String {
    env::var("OLLAMA_BASE_URL")
        .unwrap_or_else(|_| default.to_string())
        .trim_end_matches('/')
        .to_string()
}

/// The hint shown when the bundled Copilot CLI cannot be verified.
fn copilot_location_hint() -> &'static str {
    if cfg!(windows) {
        "Lägg JAIne-mappen där bara du kan skriva, till exempel i %LOCALAPPDATA%\\Programs."
    } else {
        "Lägg JAIne-mappen där bara du kan skriva, till exempel i ~/Applications \
         (inte /Applications eller /tmp)."
    }
}

/// Web mode starts without Copilot when its CLI cannot be verified; Copilot is then left out
/// of the providers instead of stopping the whole agent.
fn web_copilot(cli: PathBuf, state: PathBuf, home: PathBuf) -> Option<crate::copilot::Config> {
    if !crate::platform::trust::verified_cli(&cli) {
        eprintln!(
            "jaine-agent: Varning: Medföljande Copilot CLI kunde inte verifieras: {}. {} \
             Copilot är inte tillgänglig.",
            cli.display(),
            copilot_location_hint()
        );
        return None;
    }
    match crate::copilot::Config::for_web(cli, state, home) {
        Ok(copilot) => Some(copilot),
        Err(error) => {
            eprintln!("jaine-agent: Varning: {error} Copilot är inte tillgänglig.");
            None
        }
    }
}

pub(crate) fn simple_web() -> Result<Config, String> {
    let executable = env::current_exe().map_err(|error| error.to_string())?;
    let root =
        crate::paths::distribution_root(&executable).ok_or("Kunde inte hitta JAIne-paketet")?;
    let home = crate::platform::layout::home_dir()
        .ok_or("Hemkatalogen saknas eller är inte en absolut sökväg")?;
    let data = crate::paths::user_directories()
        .data
        .ok_or("OS-datakatalogen saknas")?;
    let state = web_copilot_state(&data)?;
    let copilot = web_copilot(crate::platform::layout::copilot_cli(&root), state, home);
    Ok(Config {
        port: 0,
        agent_token: format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4()),
        logins: Default::default(),
        cors_origin: None,
        modelm8_url: String::new(),
        modelm8_command: Some(crate::paths::modelm8_launcher(&root)),
        modelm8_process: None,
        mcp_timeout_ms: 60_000,
        ollama_base_url: ollama_base_url("http://127.0.0.1:11434"),
        ollama_model: ollama_model(),
        // Covers loading a local model, not only reaching the Ollama server.
        ollama_timeout_ms: DEFAULT_OLLAMA_TIMEOUT_MS,
        use_llm: true,
        max_tool_rounds: 12,
        source_grounded: true,
        copilot,
    })
}

fn load_from_env() -> Result<Config, ConfigError> {
    extended_session_history_enabled()?;
    let port = parse_u16("PORT", "8787")?;
    let agent_token = env::var("AGENT_TOKEN").unwrap_or_default();
    if web_modelm8_key_enabled()? {
        let transport = env::var("MODELM8_TRANSPORT").unwrap_or_default();
        let backend = env::var("TWO_C8_BASE_URL").unwrap_or_default();
        let persist = persist_sessions_enabled()
            .map_err(|_| ConfigError::Invalid("JAINE_PERSIST_SESSIONS".into()))?;
        validate_web_key_mode(&transport, &agent_token, persist, &backend)?;
    }
    let cors_origin = match env::var("JAINE_CORS_ORIGIN") {
        Ok(value) => Some(cors_origin(&value)?),
        Err(env::VarError::NotPresent) => None,
        Err(env::VarError::NotUnicode(_)) => {
            return Err(ConfigError::Invalid("JAINE_CORS_ORIGIN".into()));
        }
    };
    let modelm8_url = required("MODELM8_URL", Some("http://127.0.0.1:3028/mcp"))?;
    let modelm8_command = match env::var("MODELM8_TRANSPORT").as_deref().unwrap_or("http") {
        "http" => None,
        "stdio" => {
            let path = PathBuf::from(required("MODELM8_COMMAND", None)?);
            if !path.is_absolute() {
                return Err(ConfigError::Invalid(
                    "MODELM8_COMMAND (must be an absolute path)".into(),
                ));
            }
            Some(path)
        }
        "bundled" => {
            let executable = env::current_exe().map_err(ConfigError::Location)?;
            Some(bundled_command(&executable)?)
        }
        _ => return Err(ConfigError::Invalid("MODELM8_TRANSPORT".into())),
    };
    let mcp_timeout_ms = parse_u64("MODELM8_TIMEOUT_MS", "60000")?;
    let ollama_base_url = ollama_base_url("http://localhost:11434");
    let ollama_model = ollama_model();
    let ollama_timeout_ms = parse_u64("OLLAMA_TIMEOUT_MS", &DEFAULT_OLLAMA_TIMEOUT_MS.to_string())?;
    let use_llm = env::var("USE_LLM")
        .map(|v| !matches!(v.to_ascii_lowercase().as_str(), "false" | "0" | "no"))
        .unwrap_or(true);
    let max_tool_rounds = parse_usize("MAX_TOOL_ROUNDS", "6")?;
    let source_grounded = env::var("SOURCE_GROUNDED")
        .map(|v| !matches!(v.to_ascii_lowercase().as_str(), "false" | "0" | "no"))
        .unwrap_or(true);
    Ok(Config {
        port,
        agent_token,
        logins: Default::default(),
        cors_origin,
        modelm8_url,
        modelm8_command,
        modelm8_process: None,
        mcp_timeout_ms,
        ollama_base_url,
        ollama_model,
        ollama_timeout_ms,
        use_llm,
        max_tool_rounds,
        source_grounded,
        copilot: crate::copilot::config_from_env()?,
    })
}

#[allow(dead_code)]
static CONFIG: OnceLock<Config> = OnceLock::new();

#[allow(dead_code)]
pub fn get() -> &'static Config {
    CONFIG.get_or_init(|| load().expect("jaine-agent: config failed"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Windows needs `SystemRoot` in a cleared environment for a process to start at all.
    fn system_env() -> Vec<(&'static str, std::ffi::OsString)> {
        if cfg!(windows) {
            env::var_os("SystemRoot")
                .map(|root| vec![("SystemRoot", root)])
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    }

    #[test]
    fn default_ollama_model_is_mlx_only_on_apple_silicon() {
        assert_eq!(default_ollama_model("macos", "aarch64"), "gemma4:12b-mlx");
        for (os, arch) in [
            ("macos", "x86_64"),
            ("windows", "x86_64"),
            ("windows", "aarch64"),
            ("linux", "x86_64"),
        ] {
            assert!(
                !default_ollama_model(os, arch).contains("mlx"),
                "{os} {arch}"
            );
        }
    }

    #[test]
    fn copilot_is_left_out_when_the_cli_cannot_be_verified() {
        let missing = env::temp_dir().join(format!("jaine-no-cli-{}", uuid::Uuid::new_v4()));
        let home = env::temp_dir().canonicalize().unwrap();
        assert!(web_copilot(missing.join("copilot"), missing.join("state"), home).is_none());
    }

    #[test]
    fn web_copilot_state_is_private_and_reused() {
        use crate::platform::private_fs::existing_private_dir;

        let root = env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("jaine-web-state-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let data = root.join("JAIne").join("Data");
        let state = web_copilot_state(&data).unwrap();
        assert_eq!(state, data.join("copilot-web"));
        assert!(existing_private_dir(&state).unwrap());
        std::fs::write(state.join("config.json"), "saved").unwrap();
        assert_eq!(web_copilot_state(&data).unwrap(), state);
        assert_eq!(
            std::fs::read_to_string(state.join("config.json")).unwrap(),
            "saved"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&state).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
            std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(web_copilot_state(&data).is_err());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn web_key_mode_requires_bundled_private_ephemeral_safe_backend() {
        assert!(
            validate_web_key_mode(
                "bundled",
                "private-token",
                false,
                "https://example.test/mt-backend"
            )
            .is_ok()
        );
        assert!(
            validate_web_key_mode(
                "bundled",
                "private-token",
                false,
                "http://127.0.0.1:1234/mt-backend"
            )
            .is_ok()
        );
        assert!(
            validate_web_key_mode(
                "bundled",
                "private-token",
                false,
                "http://[::1]:1234/mt-backend"
            )
            .is_ok()
        );
        for transport in ["http", "stdio", ""] {
            assert!(
                validate_web_key_mode(transport, "private-token", false, "https://example.test")
                    .is_err()
            );
        }
        for token in ["", " ", "dev-change-me"] {
            assert!(
                validate_web_key_mode("bundled", token, false, "https://example.test").is_err()
            );
        }
        assert!(
            validate_web_key_mode("bundled", "private-token", true, "https://example.test")
                .is_err()
        );
        for url in [
            "",
            "http://example.test",
            "http://localhost:3000",
            "https://user:pass@example.test",
            "https://example.test/?key=x",
            "https://example.test/#secret",
            "file:///local",
        ] {
            assert!(
                validate_web_key_mode("bundled", "private-token", false, url).is_err(),
                "{url}"
            );
        }
    }

    #[test]
    fn cors_origin_requires_a_canonical_http_origin() {
        for value in [
            "https://example.com",
            "http://127.0.0.1:3000",
            "http://[::1]:8080",
        ] {
            assert_eq!(cors_origin(value).unwrap(), value);
        }
        for value in [
            "",
            "*",
            "null",
            "file:///tmp",
            "https://example.com/",
            "https://example.com/path",
            "https://user@example.com",
            "https://example.com?x=1",
            "https://example.com#fragment",
            "https://EXAMPLE.com",
            "http://example.com:80",
        ] {
            assert!(cors_origin(value).is_err(), "{value}");
        }
    }

    #[test]
    fn cors_origin_is_loaded_from_environment() {
        const CHILD: &str = "JAINE_CORS_TEST_CHILD";
        if let Ok(case) = env::var(CHILD) {
            let result = load_from_env();
            match case.as_str() {
                "unset" => assert!(result.unwrap().cors_origin.is_none()),
                "valid" => assert_eq!(
                    result.unwrap().cors_origin.unwrap(),
                    "https://trusted.example"
                ),
                "invalid" => assert!(
                    matches!(result, Err(ConfigError::Invalid(name)) if name == "JAINE_CORS_ORIGIN")
                ),
                _ => panic!("unexpected case"),
            }
            return;
        }
        for (case, origin) in [
            ("unset", None),
            ("valid", Some("https://trusted.example")),
            ("invalid", Some("*")),
        ] {
            let mut child = Command::new(env::current_exe().unwrap());
            child
                .args([
                    "--exact",
                    "config::tests::cors_origin_is_loaded_from_environment",
                ])
                .env_clear()
                .envs(system_env())
                .env(CHILD, case);
            if let Some(origin) = origin {
                child.env("JAINE_CORS_ORIGIN", origin);
            }
            assert!(child.status().unwrap().success(), "{case}");
        }
    }

    #[test]
    fn extended_history_requires_explicit_persistent_opt_in() {
        const CHILD: &str = "JAINE_TEST_EXTENDED_HISTORY_CONFIG";
        if let Ok(case) = env::var(CHILD) {
            let result = extended_session_history_enabled();
            match case.as_str() {
                "default" | "false" => assert!(!result.unwrap()),
                "enabled" => assert!(result.unwrap()),
                "no-persistence" | "invalid" | "invalid-persistence" => assert!(result.is_err()),
                _ => panic!("unknown case"),
            }
            return;
        }
        for (case, history, persist) in [
            ("default", None, None),
            ("false", Some("false"), None),
            ("enabled", Some("true"), Some("true")),
            ("no-persistence", Some("true"), None),
            ("invalid", Some("TRUE"), Some("true")),
            ("invalid-persistence", Some("true"), Some("invalid")),
        ] {
            let mut child = std::process::Command::new(env::current_exe().unwrap());
            child
                .args([
                    "--exact",
                    "config::tests::extended_history_requires_explicit_persistent_opt_in",
                ])
                .env_clear()
                .envs(system_env())
                .env(CHILD, case);
            if let Some(value) = history {
                child.env("JAINE_EXTENDED_SESSION_HISTORY", value);
            }
            if let Some(value) = persist {
                child.env("JAINE_PERSIST_SESSIONS", value);
            }
            assert!(child.status().unwrap().success(), "{case}");
        }
    }

    #[test]
    fn dotenv_search_order_and_development_fallback() {
        let work = Path::new("work");
        let source = Path::new("source");
        let config = Path::new("user").join("config");
        let paths = dotenv_paths(
            work,
            &source.join("target").join("agent"),
            source,
            Some(&config),
        );
        assert_eq!(
            paths,
            [
                work.join(".env"),
                source.join("target").join(".env"),
                source.join(".env"),
                config.join(".env"),
            ]
        );
        let installed = Path::new("installed").join("bin");
        assert_eq!(
            dotenv_paths(work, &installed.join("agent"), source, None),
            [work.join(".env"), installed.join(".env")]
        );
    }

    #[test]
    fn dotenv_legacy_precedence_and_user_config() {
        const CHILD: &str = "JAINE_DOTENV_TEST_CHILD";
        if let Ok(case) = env::var(CHILD) {
            let result = load_dotenv();
            if case == "invalid" {
                assert!(matches!(result, Err(ConfigError::Dotenv { .. })));
            } else {
                result.unwrap();
                assert_eq!(env::var("JAINE_DOTENV_SOURCE").unwrap(), case);
                assert_eq!(env::var("JAINE_DOTENV_EXISTING").unwrap(), "environment");
                assert!(env::var_os("JAINE_DOTENV_NOT_MERGED").is_none());
            }
            return;
        }

        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join(format!("jaine-path-test-{}", uuid::Uuid::new_v4()));
        let bin = root.join("bin");
        let work = root.join("work");
        let home = root.join("home");
        let appdata = root.join("roaming");
        let local = root.join("local");
        let xdg_config = root.join("xdg-config");
        let xdg_data = root.join("xdg-data");
        let dirs = crate::paths::user_directories_from_test(
            &home,
            &appdata,
            &local,
            &xdg_config,
            &xdg_data,
        );
        let config = dirs.config.unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let agent = bin.join(format!("agent-test{}", env::consts::EXE_SUFFIX));
        std::fs::copy(env::current_exe().unwrap(), &agent).unwrap();
        let write = |path: &Path, source: &str| {
            std::fs::write(
                path,
                format!("JAINE_DOTENV_SOURCE={source}\nJAINE_DOTENV_EXISTING=file\n"),
            )
            .unwrap();
        };
        write(&config.join(".env"), "user");
        std::fs::write(
            bin.join(".env"),
            "JAINE_DOTENV_SOURCE=bin\nJAINE_DOTENV_NOT_MERGED=bin\n",
        )
        .unwrap();
        write(&work.join(".env"), "work");
        let run = |case: &str| {
            let mut command = Command::new(&agent);
            command
                .args([
                    "--exact",
                    "config::tests::dotenv_legacy_precedence_and_user_config",
                ])
                .current_dir(&work)
                .env_clear()
                .envs(system_env())
                .env(CHILD, case)
                .env("HOME", &home)
                .env("APPDATA", &appdata)
                .env("LOCALAPPDATA", &local)
                .env("XDG_CONFIG_HOME", &xdg_config)
                .env("XDG_DATA_HOME", &xdg_data)
                .env("JAINE_DOTENV_EXISTING", "environment");
            // A process forked by another test can briefly hold the fresh copy
            // open for writing, which Linux reports as "Text file busy".
            let started = std::time::Instant::now();
            let status = loop {
                match command.status() {
                    Err(error)
                        if error.kind() == std::io::ErrorKind::ExecutableFileBusy
                            && started.elapsed() < std::time::Duration::from_secs(10) =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    result => break result.unwrap(),
                }
            };
            assert!(status.success(), "case {case}");
        };
        run("work");
        std::fs::remove_file(work.join(".env")).unwrap();
        write(&bin.join(".env"), "bin");
        run("bin");
        std::fs::remove_file(bin.join(".env")).unwrap();
        run("user");
        std::fs::write(config.join(".env"), "not valid!\n").unwrap();
        run("invalid");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn defaults_when_env_absent() {
        const CHILD: &str = "JAINE_CONFIG_DEFAULTS_TEST";
        if env::var_os(CHILD).is_none() {
            let status = Command::new(env::current_exe().unwrap())
                .args(["--exact", "config::tests::defaults_when_env_absent"])
                .env_clear()
                .envs(system_env())
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let cfg = load_from_env().unwrap();
        assert_eq!(cfg.port, 8787);
        assert!(cfg.agent_token.is_empty());
        assert_eq!(cfg.modelm8_url, "http://127.0.0.1:3028/mcp");
        assert!(cfg.modelm8_command.is_none());
        assert_eq!(cfg.mcp_timeout_ms, 60_000);
        assert_eq!(cfg.ollama_base_url, "http://localhost:11434");
        assert_eq!(
            cfg.ollama_model,
            default_ollama_model(env::consts::OS, env::consts::ARCH)
        );
        assert_eq!(cfg.ollama_timeout_ms, 900_000);
        assert!(cfg.use_llm);
        assert_eq!(cfg.max_tool_rounds, 6);
        assert!(cfg.source_grounded);
    }

    #[test]
    fn stdio_configuration_requires_absolute_command() {
        const CHILD: &str = "JAINE_CONFIG_STDIO_TEST";
        if let Ok(case) = env::var(CHILD) {
            match case.as_str() {
                "valid" => assert_eq!(
                    load_from_env().unwrap().modelm8_command,
                    Some(env::current_exe().unwrap())
                ),
                _ => assert!(load_from_env().is_err()),
            }
            return;
        }
        for (case, transport, command) in [
            ("relative", "stdio", Some("modelm8")),
            ("missing", "stdio", None),
            ("unknown", "invalid", None),
        ] {
            let mut child = Command::new(env::current_exe().unwrap());
            child
                .args([
                    "--exact",
                    "config::tests::stdio_configuration_requires_absolute_command",
                ])
                .env_clear()
                .envs(system_env())
                .env(CHILD, case)
                .env("MODELM8_TRANSPORT", transport);
            if let Some(command) = command {
                child.env("MODELM8_COMMAND", command);
            }
            assert!(
                child.status().unwrap().success(),
                "configuration case {case}"
            );
        }
        assert!(
            Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "config::tests::stdio_configuration_requires_absolute_command"
                ])
                .env_clear()
                .envs(system_env())
                .env(CHILD, "valid")
                .env("MODELM8_TRANSPORT", "stdio")
                .env("MODELM8_COMMAND", env::current_exe().unwrap())
                .status()
                .unwrap()
                .success()
        );
    }

    #[test]
    fn bundled_launcher_is_resolved_relative_to_the_relocated_agent() {
        use crate::platform::layout::{agent_binary_name, modelm8_launcher};
        let root = env::temp_dir().join(format!("jaine-bundle-config-{}", uuid::Uuid::new_v4()));
        let original = root.join("original");
        let relocated = root.join("relocated");
        let executable = original.join("bin").join(agent_binary_name());
        let launcher = modelm8_launcher(&original);
        std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
        std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        std::fs::write(&launcher, "").unwrap();
        assert_eq!(bundled_command(&executable).unwrap(), launcher);
        std::fs::rename(&original, &relocated).unwrap();
        let moved = relocated.join("bin").join(agent_binary_name());
        let moved_launcher = modelm8_launcher(&relocated);
        assert_eq!(bundled_command(&moved).unwrap(), moved_launcher);
        std::fs::remove_file(&moved_launcher).unwrap();
        let error = bundled_command(&moved).unwrap_err();
        assert!(matches!(error, ConfigError::BundledLauncher { .. }));
        std::fs::create_dir(&moved_launcher).unwrap();
        let error = bundled_command(&moved).unwrap_err();
        assert!(matches!(error, ConfigError::BundledNotFile(_)));
        std::fs::remove_dir_all(root).unwrap();
    }
}
