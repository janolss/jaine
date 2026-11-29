use std::path::Path;
use std::time::Duration;

const OLLAMA_DIAGNOSTIC_TIMEOUT: Duration = Duration::from_secs(5);

struct Report {
    ok: bool,
}

impl Report {
    fn check(&mut self, passed: bool, success: &str, failure: &str) {
        if passed {
            println!("OK {success}");
        } else {
            println!("FAIL {failure}");
            self.ok = false;
        }
    }

    fn warn(&self, message: &str) {
        println!("WARN {message}");
    }
}

fn safe_url(value: &str) -> bool {
    reqwest::Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

fn executable_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| {
        if !metadata.is_file() {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            metadata.permissions().mode() & 0o111 != 0
        }
        #[cfg(not(unix))]
        {
            true
        }
    })
}

fn inspect_config_file(report: &Report, executable: &Path) {
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    let user_config = crate::paths::user_directories().config;
    let paths = crate::config::dotenv_paths(
        &cwd,
        executable,
        Path::new(env!("CARGO_MANIFEST_DIR")),
        user_config.as_deref(),
    );
    for path in paths {
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink()
                    && std::fs::metadata(&path)
                        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
                {
                    continue;
                }
                if metadata.file_type().is_symlink() {
                    report.warn("selected .env is a symlink; ensure its target is trusted");
                }
                #[cfg(unix)]
                if let Ok(target) = std::fs::metadata(&path) {
                    use std::os::unix::fs::PermissionsExt;
                    if target.permissions().mode() & 0o077 != 0 {
                        report.warn("selected .env is accessible to group or others; restrict its permissions");
                    }
                }
                return;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return,
        }
    }
    report.warn("no .env found; environment variables and defaults are used");
}

fn copilot_setting_hint(name: &str) -> Option<&'static str> {
    match name {
        "JAINE_COPILOT_CHAT" => Some("use true or false to enable or disable Copilot chat"),
        "JAINE_COPILOT_CLI" => Some(
            "use an absolute path to the trusted, verified macOS ARM64 Copilot CLI 1.0.117; check file and directory permissions",
        ),
        "JAINE_COPILOT_STATE" => Some(
            "use an absolute path to an existing private directory with trusted, non-symlink parents",
        ),
        "JAINE_COPILOT_MODEL" => Some("set a valid non-empty Copilot model name"),
        "JAINE_COPILOT_TOKEN" => {
            Some("omit the server token for per-session PAT, or set a non-empty server token")
        }
        "JAINE_COPILOT_TIMEOUT_MS" => Some("set a timeout between 1000 and 300000 ms"),
        _ => None,
    }
}

pub async fn run(check_ollama: bool, check_modelm8: bool) -> bool {
    let mut report = Report { ok: true };
    let executable = match std::env::current_exe() {
        Ok(path) => path,
        Err(_) => {
            println!("FAIL cannot locate agent executable");
            return false;
        }
    };
    inspect_config_file(&report, &executable);
    let config = match crate::config::load() {
        Ok(config) => {
            println!("OK agent configuration parsed");
            config
        }
        Err(error) => {
            // Paths, dotenv contents and manifest errors can contain secrets.
            match error {
                crate::config::ConfigError::Missing(name)
                | crate::config::ConfigError::Invalid(name) => {
                    println!("FAIL invalid or missing agent setting: {name}");
                    if let Some(hint) = copilot_setting_hint(&name) {
                        println!("INFO Copilot: {hint}");
                        println!(
                            "INFO Copilot checks stop at the first configuration error; authentication and model access were not tested"
                        );
                    }
                }
                crate::config::ConfigError::Dotenv { .. } => {
                    println!(
                        "FAIL selected .env is unreadable or invalid; check its syntax and permissions"
                    );
                }
                crate::config::ConfigError::Location(_) => {
                    println!("FAIL cannot locate agent configuration");
                }
                _ => {
                    println!(
                        "FAIL cannot locate bundled modelM8 launcher; check the distribution layout"
                    );
                }
            }
            return false;
        }
    };

    if config.copilot.is_some() {
        println!(
            "OK Copilot local configuration accepted, including CLI trust and state directory checks"
        );
        println!("INFO Copilot authentication, model access and CLI execution were not tested");
    } else {
        println!("INFO Copilot chat disabled; Copilot prerequisites not checked");
    }

    match crate::config::persist_sessions_enabled() {
        Ok(false) => println!("OK persistent sessions disabled"),
        Ok(true) => {
            println!("OK persistent session setting accepted");
            report.warn(
                "persistent sessions enabled; storage opening and permissions were not verified",
            );
        }
        Err(()) => report.check(
            false,
            "",
            "invalid JAINE_PERSIST_SESSIONS; expected true or false",
        ),
    }
    if matches!(crate::config::extended_session_history_enabled(), Ok(true)) {
        report.warn(
            "extended session history enabled; sensitive history and storage use may increase",
        );
    }
    report.check(
        !config.agent_token.trim().is_empty() && config.agent_token.trim() != "dev-change-me",
        "agent token is configured",
        "AGENT_TOKEN is empty or the development default; set a private token",
    );
    if config.use_llm {
        report.check(
            safe_url(&config.ollama_base_url) && !config.ollama_model.trim().is_empty(),
            "Ollama URL and model are configured",
            "check OLLAMA_BASE_URL and OLLAMA_MODEL; URL must be HTTP(S) without credentials, query or fragment",
        );
        if check_ollama {
            report.check(
                config.ollama_timeout_ms > 0,
                "Ollama timeout is configured",
                "OLLAMA_TIMEOUT_MS must be greater than zero for diagnostics",
            );
        }
    } else {
        println!("OK LLM disabled; Ollama settings not checked");
    }

    match &config.modelm8_command {
        None => {
            report.check(
                safe_url(&config.modelm8_url),
                "modelM8 HTTP URL is configured",
                "check MODELM8_URL; use HTTP(S) without credentials, query or fragment",
            );
        }
        Some(command) => {
            report.check(
                executable_file(command),
                "modelM8 launcher is a regular executable file",
                "modelM8 launcher is missing, not a regular file or not executable",
            );
            report.check(
                crate::compatibility::validate_bundled(command, &executable).is_ok(),
                "modelM8 compatibility check passed or external launcher selected",
                "bundled modelM8 manifest missing, invalid or incompatible",
            );
            let is_bundled = crate::compatibility::bundled_paths(&executable)
                .ok()
                .and_then(|(root, bundled)| {
                    let same = command == &bundled
                        || std::fs::canonicalize(command)
                            .ok()
                            .zip(std::fs::canonicalize(&bundled).ok())
                            .is_some_and(|(a, b)| a == b);
                    same.then_some(root)
                });
            if let Some(root) = is_bundled {
                report.check(
                    executable_file(&root.join("modelm8/runtime/node")),
                    "bundled Node runtime is a regular executable file",
                    "bundled Node runtime is missing, not a regular file or not executable",
                );
                report.check(
                    std::env::var("TWO_C8_BASE_URL").is_ok_and(|value| safe_url(value.trim())),
                    "2c8 backend URL is configured",
                    "check TWO_C8_BASE_URL; use HTTP(S) without credentials, query or fragment",
                );
                if crate::config::web_modelm8_key_enabled().unwrap_or(false) {
                    println!(
                        "INFO 2c8 key must be supplied in the local web UI after agent startup"
                    );
                } else {
                    report.check(
                        std::env::var("TWO_C8_API_KEY").is_ok_and(|value| !value.trim().is_empty()),
                        "2c8 API key is configured",
                        "TWO_C8_API_KEY is missing or empty",
                    );
                }
            } else {
                report.warn("external launcher configuration and dependencies were not inspected");
            }
        }
    }
    if check_modelm8 {
        println!(
            "INFO modelM8 declarations are not proof of identity, behavior or backend authentication; 2c8 backend check remains unavailable"
        );
        if config.modelm8_command.is_some() {
            println!(
                "INFO the check uses a separate trusted launcher with placeholder backend settings; it is not the agent's process and may perform its own actions"
            );
        } else {
            println!(
                "INFO HTTP requests may reach different instances; this result is not bound to later requests"
            );
        }
        if !report.ok {
            println!("INFO modelM8 check skipped due to local configuration failure");
        } else {
            match crate::doctor_modelm8::check(&config).await {
                Ok(version) => println!(
                    "OK modelM8 reported version {version} and a valid schema-1 diagnostic declaration"
                ),
                Err(error) => {
                    use crate::doctor_modelm8::Error;
                    let message = match error {
                        Error::Timeout => "modelM8 declaration check timed out or has zero timeout",
                        Error::Start => "modelM8 diagnostic transport or launcher could not start",
                        Error::Initialize => "modelM8 MCP initialization failed",
                        Error::Unsupported => {
                            "modelM8 diagnostic resource is unavailable; older versions may not support it"
                        }
                        Error::Read => "modelM8 diagnostic resource request failed",
                        Error::Invalid => {
                            "modelM8 diagnostic declaration or server information is invalid or unsupported"
                        }
                        Error::Cleanup => "modelM8 diagnostic cleanup failed",
                    };
                    report.check(false, "", message);
                }
            }
        }
    } else if !check_ollama {
        println!("INFO offline checks only; no service, authentication or runtime was tested");
    } else if !config.use_llm {
        println!("INFO USE_LLM=false; Ollama connectivity check skipped");
    } else if !report.ok {
        println!("INFO Ollama connectivity check skipped due to local configuration failure");
    } else {
        let timeout =
            Duration::from_millis(config.ollama_timeout_ms).min(OLLAMA_DIAGNOSTIC_TIMEOUT);
        println!(
            "INFO checking Ollama /api/tags with timeout {} ms; no MCP or 2c8 connection",
            timeout.as_millis()
        );
        let result = match crate::ollama::OllamaClient::for_diagnostics(&config, timeout) {
            Ok(client) => client.list_models_strict().await,
            Err(error) => Err(error),
        };
        match result {
            Ok(models) => {
                println!("OK Ollama server responded with a valid model list");
                report.check(
                    models.contains(&config.ollama_model),
                    "configured Ollama model is present",
                    "configured Ollama model is missing from the server model list",
                );
            }
            Err(error) => match crate::provider::ProviderError::kind(&error) {
                crate::provider::ProviderErrorKind::Timeout => {
                    report.check(false, "", "Ollama server request timed out");
                }
                crate::provider::ProviderErrorKind::Unavailable => {
                    report.check(false, "", "Ollama server is unreachable");
                }
                _ => report.check(
                    false,
                    "",
                    "Ollama server request failed or returned an invalid response",
                ),
            },
        }
        println!("INFO model inference, authentication and runtime were not tested");
    }
    report.ok
}
