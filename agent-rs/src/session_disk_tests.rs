use super::*;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

#[test]
#[cfg_attr(windows, ignore = "W-A: needs the Windows private_fs implementation")]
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
