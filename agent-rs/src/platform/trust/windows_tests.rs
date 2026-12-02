use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jaine-trust-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn command(program: &str, args: &[&std::ffi::OsStr]) -> bool {
    std::process::Command::new(program)
        .args(args)
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn relative_and_dotted_paths_are_not_trusted() {
    assert!(!trusted_directory(Path::new("relative"), false));
    assert!(!trusted_directory(
        Path::new(r"C:\Windows\..\Windows"),
        false
    ));
    assert!(!trusted_directory(
        Path::new(r"C:\no\such\directory"),
        false
    ));
}

#[test]
fn the_windows_directory_is_trusted() {
    let root = std::env::var_os("SystemRoot").expect("SystemRoot is set");
    assert!(trusted_directory(Path::new(&root), false));
}

#[test]
fn a_directory_that_users_can_modify_is_not_trusted() {
    let dir = scratch("everyone");
    // The profile's temporary directory belongs to the user and only the user, SYSTEM and
    // Administrators can write in it.
    assert!(trusted_directory(&dir, false));
    assert!(command(
        "icacls",
        &[
            dir.as_os_str(),
            "/grant".as_ref(),
            "*S-1-1-0:(OI)(CI)(M)".as_ref()
        ]
    ));
    assert!(!trusted_directory(&dir, false));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_junction_on_the_path_is_not_trusted() {
    let dir = scratch("junction");
    let target = dir.join("target");
    std::fs::create_dir(&target).unwrap();
    let link = dir.join("link");
    assert!(command(
        "cmd",
        &[
            "/C".as_ref(),
            "mklink".as_ref(),
            "/J".as_ref(),
            link.as_os_str(),
            target.as_os_str()
        ]
    ));
    assert!(trusted_directory(&target, false));
    assert!(!trusted_directory(&link, false));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_is_not_a_trusted_directory_and_an_unknown_program_is_not_verified() {
    let dir = scratch("file");
    let file = dir.join("copilot.exe");
    std::fs::write(&file, b"not the real program").unwrap();
    assert!(!trusted_directory(&file, false));
    assert!(!verified_cli(&file));
    assert!(!verified_cli(&dir.join("missing.exe")));
    let _ = std::fs::remove_dir_all(&dir);
}
