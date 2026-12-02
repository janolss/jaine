//! File names, locations and start commands that differ between operating systems.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub(crate) use super::process::Launch;

/// The user's home directory, if the OS gives an absolute one (`HOME` on macOS,
/// `USERPROFILE` on Windows).
pub(crate) fn home_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

pub(crate) fn agent_binary_name() -> &'static str {
    if cfg!(windows) {
        "jaine-agent.exe"
    } else {
        "jaine-agent"
    }
}

/// The modelM8 start file of a distribution whose root is `root`.
pub(crate) fn modelm8_launcher(root: &Path) -> PathBuf {
    if cfg!(windows) {
        root.join(r"modelm8\bin\modelm8.cmd")
    } else {
        root.join("modelm8/bin/modelm8")
    }
}

/// The Node.js runtime that ships with modelM8.
pub(crate) fn modelm8_node(root: &Path) -> PathBuf {
    modelm8_node_for(cfg!(windows), root)
}

fn modelm8_node_for(windows: bool, root: &Path) -> PathBuf {
    let node = if windows { "node.exe" } else { "node" };
    root.join("modelm8").join("runtime").join(node)
}

/// The Copilot CLI of a distribution whose root is `root`.
pub(crate) fn copilot_cli(root: &Path) -> PathBuf {
    if cfg!(windows) {
        root.join(r"copilot\bin\copilot.exe")
    } else {
        root.join("copilot/bin/copilot")
    }
}

/// Every distribution target the agent knows: `(OS, architecture, target name)` as named in
/// `modelm8.lock.json` and in `scripts/platforms.py`. Tier 1 is `macos-arm64` and `windows-x64`;
/// `macos-x64` and `windows-arm64` are tier 2. `linux-x64` is only the CI check on Linux; there
/// is no release.
pub(crate) const TARGETS: [(&str, &str, &str); 5] = [
    ("macos", "aarch64", "macos-arm64"),
    ("windows", "x86_64", "windows-x64"),
    ("macos", "x86_64", "macos-x64"),
    ("windows", "aarch64", "windows-arm64"),
    ("linux", "x86_64", "linux-x64"),
];

/// The distribution target for an OS and architecture (as in `std::env::consts`).
pub(crate) fn target_for(os: &str, arch: &str) -> Option<&'static str> {
    TARGETS
        .iter()
        .find(|(target_os, target_arch, _)| *target_os == os && *target_arch == arch)
        .map(|(_, _, target)| *target)
}

/// The supported target names, for error messages.
pub(crate) fn supported_targets() -> String {
    TARGETS
        .iter()
        .map(|(_, _, target)| *target)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The distribution target of this build; `None` for hosts without one.
pub(crate) fn host_target() -> Option<&'static str> {
    target_for(std::env::consts::OS, std::env::consts::ARCH)
}

/// How to start a modelM8 launcher. `bundled_root` is the distribution root when the
/// launcher is the one that ships with the agent.
///
/// A bundled modelM8 whose `modelm8/manifest.json` has a `launch` object uses that (see
/// [`manifest_launch`]). Otherwise Unix runs the launcher script itself and Windows runs the
/// bundled Node.js directly, so that no `cmd.exe` stands between the agent and the process it
/// must be able to stop.
pub(crate) fn modelm8_launch(
    command: &Path,
    bundled_root: Option<&Path>,
) -> Result<Launch, String> {
    if let Some(root) = bundled_root {
        let manifest = std::fs::read(root.join("modelm8").join("manifest.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
        if let Some(launch) = manifest.as_ref().and_then(|value| value.get("launch")) {
            return manifest_launch(&root.join("modelm8"), launch);
        }
    }
    launch_for(cfg!(windows), command, bundled_root)
}

/// The fixed layout. `windows` selects the Windows form so that both can be tested on any OS.
fn launch_for(
    windows: bool,
    command: &Path,
    bundled_root: Option<&Path>,
) -> Result<Launch, String> {
    let cwd = command
        .parent()
        .ok_or("modelM8 command has no parent directory")?
        .to_path_buf();
    match (windows, bundled_root) {
        (true, Some(root)) => {
            let node = modelm8_node_for(true, root);
            let entry = root
                .join("modelm8")
                .join("app")
                .join("dist")
                .join("index.js");
            if !node.is_file() || !entry.is_file() {
                return Err("the bundled modelM8 runtime is incomplete".into());
            }
            Ok(Launch {
                program: node,
                args: vec![entry.into_os_string()],
                env: vec![(OsString::from("MODELM8_ENV"), OsString::from("production"))],
                cwd,
            })
        }
        _ => Ok(Launch {
            program: command.to_path_buf(),
            args: Vec::new(),
            env: Vec::new(),
            cwd,
        }),
    }
}

/// A path from the manifest must stay inside the modelM8 directory: no absolute path (also not
/// in the other OS's notation), no drive letter and no `..`.
fn relative_and_inside(value: &str) -> bool {
    let bytes = value.as_bytes();
    !value.is_empty()
        && !value.starts_with(['/', '\\'])
        && !(bytes.len() >= 2 && bytes[1] == b':')
        && !Path::new(value).has_root()
        && value.split(['/', '\\']).all(|part| part != "..")
}

/// The optional `launch` object of the modelM8 manifest: `{"program": "runtime/node",
/// "args": ["app/dist/index.js"], "env": {"MODELM8_ENV": "production"}}`. `program` and every
/// argument that is not an option (starting with `-`) must be relative and stay inside
/// `modelm8_dir`; the process starts with `modelm8_dir` as its working directory, so relative
/// arguments resolve against it. `args` and `env` are optional.
pub(crate) fn manifest_launch(
    modelm8_dir: &Path,
    launch: &serde_json::Value,
) -> Result<Launch, String> {
    const INVALID: &str = "the modelM8 manifest has an invalid launch declaration";
    let object = launch.as_object().ok_or(INVALID)?;
    let program = object
        .get("program")
        .and_then(|value| value.as_str())
        .filter(|value| relative_and_inside(value))
        .ok_or(INVALID)?;
    let mut args = Vec::new();
    let declared = match object.get("args") {
        None => &[][..],
        Some(value) => value.as_array().ok_or(INVALID)?.as_slice(),
    };
    for arg in declared {
        let arg = arg.as_str().ok_or(INVALID)?;
        let option = arg.starts_with('-') && !arg.contains(['/', '\\']);
        if !option && !relative_and_inside(arg) {
            return Err(INVALID.into());
        }
        args.push(OsString::from(arg));
    }
    let mut env = Vec::new();
    if let Some(value) = object.get("env") {
        for (name, value) in value.as_object().ok_or(INVALID)? {
            let value = value.as_str().ok_or(INVALID)?;
            if name.is_empty() || name.contains(['=', '\0']) || value.contains('\0') {
                return Err(INVALID.into());
            }
            env.push((OsString::from(name), OsString::from(value)));
        }
    }
    let program = modelm8_dir.join(program);
    if !program.is_file() {
        return Err("the bundled modelM8 runtime is incomplete".into());
    }
    Ok(Launch {
        program,
        args,
        env,
        cwd: modelm8_dir.to_path_buf(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fake_layout(windows: bool, with_entry: bool) -> PathBuf {
        let root = std::env::temp_dir().join(format!("jaine-layout-{}", uuid::Uuid::new_v4()));
        let modelm8 = root.join("modelm8");
        let node = if windows { "node.exe" } else { "node" };
        std::fs::create_dir_all(modelm8.join("runtime")).unwrap();
        std::fs::create_dir_all(modelm8.join("app").join("dist")).unwrap();
        std::fs::write(modelm8.join("runtime").join(node), "").unwrap();
        if with_entry {
            std::fs::write(modelm8.join("app").join("dist").join("index.js"), "").unwrap();
        }
        root
    }

    #[cfg(unix)]
    #[test]
    fn unix_runs_the_launcher_itself() {
        let launch =
            modelm8_launch(Path::new("/d/modelm8/bin/modelm8"), Some(Path::new("/d"))).unwrap();
        assert_eq!(launch.program, Path::new("/d/modelm8/bin/modelm8"));
        assert!(launch.args.is_empty() && launch.env.is_empty());
        assert_eq!(launch.cwd, Path::new("/d/modelm8/bin"));
        assert_eq!(
            modelm8_launcher(Path::new("/d")),
            Path::new("/d/modelm8/bin/modelm8")
        );
        assert_eq!(agent_binary_name(), "jaine-agent");
    }

    #[test]
    fn this_host_has_a_target() {
        assert!(host_target().is_some());
    }

    #[test]
    fn targets_are_unique_and_listed() {
        assert_eq!(target_for("windows", "x86_64"), Some("windows-x64"));
        assert_eq!(target_for("macos", "aarch64"), Some("macos-arm64"));
        assert_eq!(target_for("windows", "x86"), None);
        let listed = supported_targets();
        for (_, _, target) in TARGETS {
            assert!(listed.contains(target));
            assert_eq!(TARGETS.iter().filter(|t| t.2 == target).count(), 1);
        }
    }

    #[test]
    fn windows_form_runs_node_directly_on_any_os() {
        let root = fake_layout(true, true);
        let command = root.join("modelm8").join("bin").join("modelm8.cmd");
        let launch = launch_for(true, &command, Some(&root)).unwrap();
        assert!(launch.program.ends_with("node.exe"));
        assert_eq!(launch.args.len(), 1);
        assert_eq!(
            launch.env,
            vec![(OsString::from("MODELM8_ENV"), OsString::from("production"))]
        );
        assert_eq!(launch.cwd, command.parent().unwrap());
        let external = launch_for(true, &command, None).unwrap();
        assert_eq!(external.program, command);
        assert!(external.args.is_empty() && external.env.is_empty());
        std::fs::remove_dir_all(root).unwrap();
        let root = fake_layout(true, false);
        let command = root.join("modelm8").join("bin").join("modelm8.cmd");
        assert!(launch_for(true, &command, Some(&root)).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn manifest_launch_is_read_and_confined() {
        let root = fake_layout(false, true);
        let dir = root.join("modelm8");
        let ok = manifest_launch(
            &dir,
            &json!({"program": "runtime/node", "args": ["--x", "app/dist/index.js"],
                    "env": {"MODELM8_ENV": "production"}}),
        )
        .unwrap();
        assert_eq!(ok.program, dir.join("runtime/node"));
        assert_eq!(
            ok.args,
            vec![OsString::from("--x"), OsString::from("app/dist/index.js")]
        );
        assert_eq!(ok.cwd, dir);
        assert_eq!(ok.env.len(), 1);
        for bad in [
            json!({"program": "/bin/sh"}),
            json!({"program": "C:\\node.exe"}),
            json!({"program": "\\node.exe"}),
            json!({"program": "../x"}),
            json!({"program": "runtime\\..\\..\\x"}),
            json!({"program": "runtime/node", "args": ["/etc/passwd"]}),
            json!({"program": "runtime/node", "args": ["../x"]}),
            json!({"program": "runtime/node", "args": "x"}),
            json!({"program": "runtime/node", "env": {"A=B": "x"}}),
            json!({"program": "runtime/missing"}),
            json!({"args": []}),
            json!("node"),
        ] {
            assert!(manifest_launch(&dir, &bad).is_err(), "{bad}");
        }
        // The manifest is preferred over the fixed layout.
        std::fs::write(
            dir.join("manifest.json"),
            json!({"launch": {"program": "runtime/node"}}).to_string(),
        )
        .unwrap();
        let launch = modelm8_launch(&dir.join("bin").join("modelm8"), Some(&root)).unwrap();
        assert_eq!(launch.program, dir.join("runtime/node"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
