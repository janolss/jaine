use super::*;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, mpsc};

#[test]
fn unlock_retries_interruptions_and_reports_sanitized_failure() {
    const MODE: &str = "JAINE_TEST_UNLOCK_LOG";
    if let Some(mode) = std::env::var_os(MODE) {
        let mut attempts = 0;
        unlock_with_retry(|| {
            attempts += 1;
            if attempts == 1 {
                Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
            } else if mode == "failure" {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "/private/path SECRET",
                ))
            } else {
                Ok(())
            }
        });
        assert_eq!(attempts, 2);
        return;
    }
    for mode in ["success", "failure"] {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "session_disk::tests::unlock_retries_interruptions_and_reports_sanitized_failure",
                "--nocapture",
            ])
            .env(MODE, mode)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            if mode == "failure" {
                "jaine-agent: failed to release session storage lock\n"
            } else {
                ""
            }
        );
    }
}

#[test]
fn lock_remains_held_until_last_disk_user_finishes() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("session-lock-lifetime-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let disk = Arc::new(Disk::open(&data).unwrap().0);
    let worker_disk = Arc::clone(&disk);
    let (request, work) = mpsc::channel();
    let (reply, result) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        work.recv().unwrap();
        reply.send(worker_disk.save(&HashMap::new())).unwrap();
        work.recv().unwrap();
    });
    drop(disk);
    assert_eq!(
        Disk::open(&data).err().as_deref(),
        Some("session store is already in use or cannot be locked")
    );
    request.send(()).unwrap();
    result.recv().unwrap().unwrap();
    assert_eq!(
        Disk::open(&data).err().as_deref(),
        Some("session store is already in use or cannot be locked")
    );
    request.send(()).unwrap();
    worker.join().unwrap();
    let (disk, _) = Disk::open(&data).unwrap();
    drop(disk);
    fs::remove_dir_all(root).unwrap();
}
