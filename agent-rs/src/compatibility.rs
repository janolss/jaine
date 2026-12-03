use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CompatibilityError {
    #[error("cannot locate {path}: {source}")]
    Location {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot read modelM8 manifest {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid modelM8 manifest {path}: {source}")]
    Manifest {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("incompatible bundled modelM8: {0}")]
    Incompatible(String),
}

#[derive(Deserialize)]
struct Manifest {
    name: String,
    target: String,
    mcp: Mcp,
    compatibility: Compatibility,
}

#[derive(Deserialize)]
struct Mcp {
    transports: Vec<String>,
}

#[derive(Deserialize)]
struct Compatibility {
    jaine: String,
    #[serde(rename = "jaineRevision")]
    jaine_revision: String,
    #[serde(default, rename = "additionalJaine")]
    additional_jaine: Vec<TestedJaine>,
}

#[derive(Deserialize)]
struct TestedJaine {
    jaine: String,
    #[serde(rename = "jaineRevision")]
    jaine_revision: String,
}

fn validate_manifest(
    manifest: &Manifest,
    os: &str,
    arch: &str,
    agent_version: &str,
) -> Result<(), CompatibilityError> {
    let Some(target) = crate::platform::layout::target_for(os, arch) else {
        return Err(CompatibilityError::Incompatible(format!(
            "the bundled modelM8 package supports only these targets: {}",
            crate::platform::layout::supported_targets()
        )));
    };
    if manifest.name != "modelM8"
        || manifest.target != target
        || !manifest
            .mcp
            .transports
            .iter()
            .any(|transport| transport == "stdio")
    {
        return Err(CompatibilityError::Incompatible(
            "unexpected name, platform, or missing STDIO transport".into(),
        ));
    }
    validate_compatibility(&manifest.compatibility, agent_version)
}

fn validate_compatibility(
    compatibility: &Compatibility,
    agent_version: &str,
) -> Result<(), CompatibilityError> {
    let entries = std::iter::once((&compatibility.jaine, &compatibility.jaine_revision)).chain(
        compatibility
            .additional_jaine
            .iter()
            .map(|entry| (&entry.jaine, &entry.jaine_revision)),
    );
    let required = format!("={agent_version}");
    let mut matched = false;
    for (constraint, revision) in entries {
        let valid_constraint = constraint.strip_prefix('=').is_some_and(|version| {
            let parts: Vec<_> = version.split('.').collect();
            parts.len() == 3
                && parts.iter().all(|part| {
                    !part.is_empty()
                        && (part.len() == 1 || !part.starts_with('0'))
                        && part.bytes().all(|byte| byte.is_ascii_digit())
                })
        });
        if !valid_constraint {
            return Err(CompatibilityError::Incompatible(format!(
                "invalid exact JAIne version constraint {constraint}"
            )));
        }
        let revision = revision.as_bytes();
        if revision.len() != 40
            || !revision
                .iter()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
        {
            return Err(CompatibilityError::Incompatible(
                "invalid tested JAIne revision in modelM8 manifest".into(),
            ));
        }
        matched |= constraint == &required;
    }
    if !matched {
        return Err(CompatibilityError::Incompatible(format!(
            "JAIne {agent_version} is not covered by modelM8's declared constraints"
        )));
    }
    Ok(())
}

pub fn bundled_paths(executable: &Path) -> Result<(PathBuf, PathBuf), CompatibilityError> {
    let Some(root) = crate::paths::distribution_root(executable) else {
        return Err(CompatibilityError::Incompatible(
            "cannot locate the agent distribution directory".into(),
        ));
    };
    let launcher = crate::paths::modelm8_launcher(&root);
    Ok((root, launcher))
}

pub fn validate_bundled(command: &Path, executable: &Path) -> Result<(), CompatibilityError> {
    let (root, bundled) = bundled_paths(executable)?;
    let is_bundled = if command == bundled {
        true
    } else if bundled
        .try_exists()
        .map_err(|source| CompatibilityError::Location {
            path: bundled.clone(),
            source,
        })?
    {
        let bundled_path =
            fs::canonicalize(&bundled).map_err(|source| CompatibilityError::Location {
                path: bundled.clone(),
                source,
            })?;
        let command_path =
            fs::canonicalize(command).map_err(|source| CompatibilityError::Location {
                path: command.to_path_buf(),
                source,
            })?;
        bundled_path == command_path
    } else {
        false
    };
    if !is_bundled {
        return Ok(());
    }

    let path = root.join("modelm8/manifest.json");
    let bytes = fs::read(&path).map_err(|source| CompatibilityError::Read {
        path: path.clone(),
        source,
    })?;
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|source| CompatibilityError::Manifest { path, source })?;
    validate_manifest(
        &manifest,
        std::env::consts::OS,
        std::env::consts::ARCH,
        env!("CARGO_PKG_VERSION"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    struct Fixture {
        root: PathBuf,
        executable: PathBuf,
        command: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("jaine-compat-{}", uuid::Uuid::new_v4()));
            let executable = root
                .join("bin")
                .join(crate::platform::layout::agent_binary_name());
            let command = crate::platform::layout::modelm8_launcher(&root);
            fs::create_dir_all(executable.parent().unwrap()).unwrap();
            fs::create_dir_all(command.parent().unwrap()).unwrap();
            fs::write(&executable, "").unwrap();
            fs::write(&command, "").unwrap();
            Self {
                root,
                executable,
                command,
            }
        }

        fn manifest(&self, value: &Value) {
            fs::write(
                self.root.join("modelm8").join("manifest.json"),
                value.to_string(),
            )
            .unwrap();
        }

        fn valid_manifest() -> Value {
            json!({
                "name": "modelM8",
                "target": crate::platform::layout::host_target().unwrap_or("macos-arm64"),
                "mcp": {"transports": ["stdio", "http"]},
                "compatibility": {
                    "jaine": format!("={}", env!("CARGO_PKG_VERSION")),
                    "jaineRevision": "aa16729db7b3c0fa9be2c81e27c5ce695ce01cfb"
                }
            })
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.root).unwrap();
        }
    }

    #[test]
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    fn bundled_manifest_accepts_tested_version() {
        let fixture = Fixture::new();
        fixture.manifest(&Fixture::valid_manifest());
        validate_bundled(&fixture.command, &fixture.executable).unwrap();
    }

    #[test]
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64")
    )))]
    fn bundled_manifest_rejects_unsupported_host() {
        let fixture = Fixture::new();
        fixture.manifest(&Fixture::valid_manifest());
        let error = validate_bundled(&fixture.command, &fixture.executable).unwrap_err();
        assert!(error.to_string().contains("supports only these targets"));
    }

    #[test]
    fn manifest_platforms_are_exact_and_host_specific() {
        use crate::platform::layout::TARGETS;
        let mut value = Fixture::valid_manifest();
        for (os, arch, target) in TARGETS {
            value["target"] = json!(target);
            let manifest: Manifest = serde_json::from_value(value.clone()).unwrap();
            validate_manifest(&manifest, os, arch, env!("CARGO_PKG_VERSION")).unwrap();
            let unsupported = [
                ("linux", "aarch64"),
                ("linux", "x86"),
                ("windows", "x86"),
                ("freebsd", "x86_64"),
            ];
            let others = TARGETS
                .iter()
                .filter(|other| other.2 != target)
                .map(|other| (other.0, other.1))
                .chain(unsupported);
            for (other_os, other_arch) in others {
                assert!(
                    validate_manifest(&manifest, other_os, other_arch, env!("CARGO_PKG_VERSION"))
                        .is_err(),
                    "{target} accepted on {other_os} {other_arch}"
                );
            }
        }
        let manifest: Manifest = serde_json::from_value(value).unwrap();
        let error = validate_manifest(&manifest, "windows", "x86", env!("CARGO_PKG_VERSION"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("windows-x64") && error.contains("macos-arm64"));
    }

    #[test]
    fn linux_manifest_requires_all_existing_compatibility_checks() {
        let mut value = Fixture::valid_manifest();
        value["target"] = json!("linux-x64");
        let check = |value: &Value| {
            serde_json::from_value::<Manifest>(value.clone())
                .map_err(|_| ())
                .and_then(|manifest| {
                    validate_manifest(&manifest, "linux", "x86_64", env!("CARGO_PKG_VERSION"))
                        .map_err(|_| ())
                })
        };
        assert!(check(&value).is_ok());
        let mut additional = value.clone();
        additional["compatibility"]["jaine"] = json!("=9.0.0");
        additional["compatibility"]["additionalJaine"] = json!([{
            "jaine": format!("={}", env!("CARGO_PKG_VERSION")),
            "jaineRevision": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
        }]);
        assert!(check(&additional).is_ok());
        for (section, field, invalid) in [
            ("", "name", json!("other")),
            ("", "target", json!("linux-arm64")),
            ("mcp", "transports", json!(["http"])),
            ("compatibility", "jaine", json!("=9.0.0")),
            ("compatibility", "jaine", json!(">=0.3.0")),
            ("compatibility", "jaineRevision", json!("bad")),
            (
                "compatibility",
                "additionalJaine",
                json!([{"jaine": "=1.2.3", "jaineRevision": "bad"}]),
            ),
        ] {
            let mut invalid_value = value.clone();
            if section.is_empty() {
                invalid_value[field] = invalid;
            } else {
                invalid_value[section][field] = invalid;
            }
            assert!(check(&invalid_value).is_err(), "{section}.{field}");
        }
        value.as_object_mut().unwrap().remove("mcp");
        assert!(check(&value).is_err());
    }

    #[test]
    fn bundled_manifest_rejects_missing_or_incompatible_metadata() {
        let fixture = Fixture::new();
        assert!(validate_bundled(&fixture.command, &fixture.executable).is_err());
        for (field, value) in [
            ("jaine", json!("=9.0.0")),
            ("jaineRevision", json!("not-a-revision")),
        ] {
            let mut manifest = Fixture::valid_manifest();
            manifest["compatibility"][field] = value;
            fixture.manifest(&manifest);
            assert!(
                validate_bundled(&fixture.command, &fixture.executable).is_err(),
                "{field}"
            );
        }
        let mut manifest = Fixture::valid_manifest();
        manifest["target"] = json!("linux-arm64");
        fixture.manifest(&manifest);
        assert!(validate_bundled(&fixture.command, &fixture.executable).is_err());
    }

    #[test]
    fn additional_tested_versions_are_accepted_without_broadening_the_range() {
        let mut manifest = Fixture::valid_manifest();
        manifest["compatibility"]["jaine"] = json!("=0.3.0");
        manifest["compatibility"]["additionalJaine"] = json!([{
            "jaine": "=0.3.1",
            "jaineRevision": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
        }]);
        let manifest: Manifest = serde_json::from_value(manifest).unwrap();
        validate_compatibility(&manifest.compatibility, "0.3.0").unwrap();
        validate_compatibility(&manifest.compatibility, "0.3.1").unwrap();
        assert!(validate_compatibility(&manifest.compatibility, "0.3.2").is_err());
    }

    #[test]
    fn malformed_additional_compatibility_is_rejected() {
        let mut manifest = Fixture::valid_manifest();
        manifest["compatibility"]["additionalJaine"] = json!([{
            "jaine": ">=0.3.1",
            "jaineRevision": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
        }]);
        let parsed: Manifest = serde_json::from_value(manifest.clone()).unwrap();
        assert!(validate_compatibility(&parsed.compatibility, "0.3.0").is_err());
        manifest["compatibility"]["additionalJaine"][0]["jaine"] = json!("=0.3.1");
        manifest["compatibility"]["additionalJaine"][0]["jaineRevision"] = json!("bad");
        let parsed: Manifest = serde_json::from_value(manifest).unwrap();
        assert!(validate_compatibility(&parsed.compatibility, "0.3.0").is_err());
        let mut manifest = Fixture::valid_manifest();
        manifest["compatibility"]["additionalJaine"] = json!([{"jaine": "=0.3.1"}]);
        assert!(serde_json::from_value::<Manifest>(manifest).is_err());
    }

    #[test]
    fn external_stdio_does_not_require_a_bundle_manifest() {
        let fixture = Fixture::new();
        let external = fixture.root.join("external-modelm8");
        fs::write(&external, "").unwrap();
        validate_bundled(&external, &fixture.executable).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlink_to_bundle_cannot_bypass_manifest_validation() {
        let fixture = Fixture::new();
        let alias = fixture.root.join("alias");
        std::os::unix::fs::symlink(&fixture.command, &alias).unwrap();
        assert!(validate_bundled(&alias, &fixture.executable).is_err());
    }
}
