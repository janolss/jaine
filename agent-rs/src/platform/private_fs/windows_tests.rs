//! Windows tests. They have not been run by the author (no Windows machine); the Windows CI
//! job is the first real run.

use super::*;
use crate::platform::private_fs::{LockMode, lock_exclusive};
use std::process::Command;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("jaine-pf-{}", uuid::Uuid::new_v4()));
        private_dir(&path).expect("private temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sids_of(file: &File) -> Vec<String> {
    let (_, entries) = security(file).expect("security info");
    entries.into_iter().map(|(_, sid)| sid).collect()
}

#[test]
fn a_new_file_and_directory_are_private_with_only_trusted_entries() {
    let dir = TempDir::new();
    let file_path = dir.0.join("a.json");
    let file = open_private(&file_path, true).unwrap();
    assert!(is_private_file(&file));
    assert!(no_extended_acl(&file) && no_acl_grants(&file));
    let user = user_sid().unwrap().to_string();
    let sids = sids_of(&file);
    assert!(sids.contains(&user));
    for sid in &sids {
        assert!(
            sid == &user || sid == SID_SYSTEM || sid == SID_ADMINISTRATORS,
            "{sid}"
        );
    }
    let handle = open_handle(&dir.0, READ_CONTROL, OPEN_EXISTING, true, false).unwrap();
    assert!(is_private_dir(&handle));
    assert_eq!(private_dir(&dir.0), Ok(()));
    assert_eq!(existing_private_dir(&dir.0), Ok(true));
    assert_eq!(existing_private_dir(&dir.0.join("none")), Ok(false));
}

#[test]
fn error_texts_match_the_unix_ones() {
    let dir = TempDir::new();
    assert_eq!(
        open_private(&dir.0.join("missing"), false).unwrap_err(),
        "cannot open session file"
    );
    let path = dir.0.join("x");
    drop(create_new_private(&path).unwrap());
    assert_eq!(
        create_new_private(&path).unwrap_err(),
        "cannot create session data"
    );
}

#[test]
fn everyone_read_makes_a_file_and_directory_non_private() {
    let dir = TempDir::new();
    let path = dir.0.join("a.json");
    drop(open_private(&path, true).unwrap());
    for target in [&path, &dir.0] {
        let output = Command::new("icacls")
            .arg(target)
            .args(["/grant", "*S-1-1-0:R"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
    assert_eq!(
        open_private(&path, false).unwrap_err(),
        "session file is not private or is not a regular file"
    );
    assert!(!private_exists(&path));
    assert_eq!(
        private_dir(&dir.0).unwrap_err(),
        "session directory has an unsafe ACL"
    );
}

#[test]
fn junctions_and_symlinks_are_rejected() {
    let dir = TempDir::new();
    let target = dir.0.join("target");
    private_dir(&target).unwrap();
    let junction = dir.0.join("junction");
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&target)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    assert!(private_dir(&junction).is_err());
    assert!(existing_private_dir(&junction).is_err());
    assert!(create_parents(&junction.join("sub")).is_err());

    // Creating a symbolic link needs a privilege; skip that part without it.
    let file_target = dir.0.join("file");
    drop(open_private(&file_target, true).unwrap());
    let link = dir.0.join("link");
    if std::os::windows::fs::symlink_file(&file_target, &link).is_ok() {
        assert!(open_private(&link, false).is_err());
        assert!(!private_exists(&link));
    }
    let dir_link = dir.0.join("dirlink");
    if std::os::windows::fs::symlink_dir(&target, &dir_link).is_ok() {
        assert!(private_dir(&dir_link).is_err());
    }
}

#[test]
fn a_hard_link_is_counted_and_rejected() {
    let dir = TempDir::new();
    let path = dir.0.join("a");
    let file = open_private(&path, true).unwrap();
    assert_eq!(link_count(&file).unwrap(), 1);
    let other = dir.0.join("b");
    fs::hard_link(&path, &other).unwrap();
    assert_eq!(link_count(&file).unwrap(), 2);
    assert!(!is_private_file(&file));
    assert!(open_private(&path, false).is_err());
    assert!(open_private(&other, false).is_err());
}

#[test]
fn file_identity_tells_files_apart() {
    let dir = TempDir::new();
    let a = open_private(&dir.0.join("a"), true).unwrap();
    let again = open_private(&dir.0.join("a"), false).unwrap();
    let b = open_private(&dir.0.join("b"), true).unwrap();
    assert_eq!(file_identity(&a).unwrap(), file_identity(&again).unwrap());
    assert_ne!(file_identity(&a).unwrap(), file_identity(&b).unwrap());
}

#[test]
fn replace_private_works_while_a_reader_has_the_file_open() {
    let dir = TempDir::new();
    let path = dir.0.join("agent.json");
    replace_private(&path, b"old").unwrap();
    let _reader = open_private(&path, false).unwrap();
    replace_private(&path, b"new").unwrap();
    assert_eq!(read_private(&path, 100).unwrap(), b"new");
    // No temporary file is left behind.
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn append_writes_go_to_the_end() {
    let dir = TempDir::new();
    let path = dir.0.join("log");
    for text in ["one,", "two"] {
        let mut file = open_private_append(&path).unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }
    assert_eq!(read_private(&path, 100).unwrap(), b"one,two");
}

#[test]
fn sync_dir_succeeds_on_a_directory() {
    let dir = TempDir::new();
    sync_dir(&dir.0).unwrap();
}

#[test]
fn paths_longer_than_260_characters_work() {
    let dir = TempDir::new();
    let mut deep = dir.0.clone();
    for _ in 0..6 {
        deep.push("d".repeat(60));
    }
    assert!(deep.as_os_str().len() > 300);
    create_parents(&deep).unwrap();
    private_dir(&deep).unwrap();
    let file = deep.join("f.json");
    replace_private(&file, b"deep").unwrap();
    assert_eq!(read_private(&file, 10).unwrap(), b"deep");
}

#[test]
fn lock_is_exclusive_between_processes() {
    // Child mode: this same test binary is started with JAINE_LOCK_CHILD set.
    if let Ok(path) = std::env::var("JAINE_LOCK_CHILD") {
        let expect_locked = std::env::var("JAINE_LOCK_EXPECT").as_deref() == Ok("held");
        let file = open_private(Path::new(&path), true).unwrap();
        let result = lock_exclusive(file, LockMode::TryOnce);
        assert_eq!(result.is_err(), expect_locked);
        return;
    }
    let dir = TempDir::new();
    let path = dir.0.join("lock");
    let run_child = |expect: &str| {
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--nocapture"])
            .arg("platform::private_fs::windows::tests::lock_is_exclusive_between_processes")
            .env("JAINE_LOCK_CHILD", &path)
            .env("JAINE_LOCK_EXPECT", expect)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("1 passed"), "child did not run: {stdout}");
    };
    let lock = lock_exclusive(open_private(&path, true).unwrap(), LockMode::TryOnce).unwrap();
    run_child("held");
    drop(lock);
    run_child("free");
}
