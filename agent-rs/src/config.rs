use std::env;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use thiserror::Error;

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
}

fn load_dotenv() -> Result<(), ConfigError> {
    let cwd = env::current_dir().map_err(ConfigError::Location)?;
    let exe = env::current_exe().map_err(ConfigError::Location)?;
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut paths = vec![cwd.join(".env")];
    if let Some(exe_dir) = exe.parent() {
        paths.push(exe_dir.join(".env"));
    }
    if exe.starts_with(&manifest_dir) {
        paths.push(manifest_dir.join(".env"));
    }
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

pub fn load() -> Result<Config, ConfigError> {
    load_dotenv()?;
    load_from_env()
}

fn load_from_env() -> Result<Config, ConfigError> {
    let port = parse_u16("PORT", "8787")?;
    let agent_token = required("AGENT_TOKEN", Some("dev-change-me"))?;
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
    let ollama_base_url = env::var("OLLAMA_BASE_URL")
        .unwrap_or_else(|_| "http://localhost:11434".to_string())
        .trim_end_matches('/')
        .to_string();
    let ollama_model = env::var("OLLAMA_MODEL").unwrap_or_else(|_| "gemma4:12b-mlx".to_string());
    let ollama_timeout_ms = parse_u64("OLLAMA_TIMEOUT_MS", "120000")?;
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

    #[test]
    fn defaults_when_env_absent() {
        const CHILD: &str = "JAINE_CONFIG_DEFAULTS_TEST";
        if env::var_os(CHILD).is_none() {
            let status = Command::new(env::current_exe().unwrap())
                .args(["--exact", "config::tests::defaults_when_env_absent"])
                .env_clear()
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let cfg = load_from_env().unwrap();
        assert_eq!(cfg.port, 8787);
        assert_eq!(cfg.agent_token, "dev-change-me");
        assert_eq!(cfg.modelm8_url, "http://127.0.0.1:3028/mcp");
        assert!(cfg.modelm8_command.is_none());
        assert_eq!(cfg.mcp_timeout_ms, 60_000);
        assert_eq!(cfg.ollama_base_url, "http://localhost:11434");
        assert_eq!(cfg.ollama_model, "gemma4:12b-mlx");
        assert_eq!(cfg.ollama_timeout_ms, 120_000);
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
        let root = env::temp_dir().join(format!("jaine-bundle-config-{}", uuid::Uuid::new_v4()));
        let original = root.join("original");
        let relocated = root.join("relocated");
        let executable = original.join("bin/jaine-agent");
        let launcher = original.join("modelm8/bin/modelm8");
        std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
        std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        std::fs::write(&launcher, "").unwrap();
        assert_eq!(bundled_command(&executable).unwrap(), launcher);
        std::fs::rename(&original, &relocated).unwrap();
        assert_eq!(
            bundled_command(&relocated.join("bin/jaine-agent")).unwrap(),
            relocated.join("modelm8/bin/modelm8")
        );
        std::fs::remove_file(relocated.join("modelm8/bin/modelm8")).unwrap();
        let error = bundled_command(&relocated.join("bin/jaine-agent")).unwrap_err();
        assert!(matches!(error, ConfigError::BundledLauncher { .. }));
        std::fs::create_dir(relocated.join("modelm8/bin/modelm8")).unwrap();
        let error = bundled_command(&relocated.join("bin/jaine-agent")).unwrap_err();
        assert!(matches!(error, ConfigError::BundledNotFile(_)));
        std::fs::remove_dir_all(root).unwrap();
    }
}
