//! A private immutable file per changed session. Only the atomic manifest swap
//! publishes the change. The previous generation stays valid until directory sync.
use super::*;
use std::sync::mpsc;
use uuid::Uuid;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Part {
    pub file: Uuid,
    pub bytes: u64,
}
pub(super) type Index = HashMap<String, Part>;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub version: u8,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub extended_history: bool,
    pub parts: Index,
}

#[derive(Debug)]
pub(crate) struct SaveError {
    pub message: String,
    pub uncertain: bool,
}
impl SaveError {
    pub(super) fn uncertain(message: &str) -> Self {
        Self {
            message: message.into(),
            uncertain: true,
        }
    }
}
impl From<&str> for SaveError {
    fn from(message: &str) -> Self {
        Self {
            message: message.into(),
            uncertain: false,
        }
    }
}
impl From<String> for SaveError {
    fn from(message: String) -> Self {
        Self {
            message,
            uncertain: false,
        }
    }
}

struct Change {
    remove: Vec<String>,
    put: Option<(String, SessionRecord)>,
    done: mpsc::Sender<Result<(), SaveError>>,
}
#[derive(Clone)]
pub(crate) struct Writer(mpsc::SyncSender<Change>);

impl Writer {
    pub fn start(mut disk: Disk, records: &HashMap<String, SessionRecord>) -> Result<Self, String> {
        let removed = disk
            .index
            .keys()
            .filter(|id| !records.contains_key(*id))
            .cloned()
            .collect();
        let initial = records
            .iter()
            .filter(|(id, _)| !disk.index.contains_key(*id))
            .collect::<Vec<_>>();
        disk.commit(removed, initial, MAX_FILE_SIZE)
            .map_err(|e| e.message)?;
        let (sender, receiver) = mpsc::sync_channel::<Change>(1);
        std::thread::Builder::new()
            .name("session-writer".into())
            .spawn(move || {
                for change in receiver {
                    let put = change
                        .put
                        .as_ref()
                        .map(|(id, r)| (id, r))
                        .into_iter()
                        .collect();
                    let result = disk.commit(change.remove, put, MAX_FILE_SIZE);
                    let _ = change.done.send(result);
                }
            })
            .map_err(|_| "cannot start session writer")?;
        Ok(Self(sender))
    }
    pub fn save(
        &self,
        remove: Vec<String>,
        put: Option<(String, SessionRecord)>,
    ) -> Result<(), SaveError> {
        let (done, ack) = mpsc::channel();
        let stopped = || SaveError::uncertain("session writer stopped");
        self.0
            .send(Change { remove, put, done })
            .map_err(|_| stopped())?;
        ack.recv().map_err(|_| stopped())?
    }
}

impl Disk {
    pub(super) fn part(&self, file: Uuid) -> PathBuf {
        self.dir.join(format!("record-{file}.json"))
    }
    fn commit(
        &mut self,
        remove: Vec<String>,
        put: Vec<(&String, &SessionRecord)>,
        limit: u64,
    ) -> Result<(), SaveError> {
        if !self.index.is_empty() && !private_exists(&self.dir.join("sessions.json")) {
            return Err(SaveError::uncertain("session manifest unavailable"));
        }
        let mut next = Manifest {
            version: 2,
            extended_history: self.extended_history,
            parts: self.index.clone(),
        };
        let mut obsolete = Vec::new();
        for id in remove.iter().chain(put.iter().map(|(id, _)| *id)) {
            if let Some(old) = next.parts.remove(id) {
                obsolete.push(old.file);
            }
        }
        let mut size = next.parts.values().map(|part| part.bytes).sum::<u64>();
        let mut created = Vec::new();
        let result = (|| -> Result<(), SaveError> {
            for (id, record) in put {
                let bytes = serde_json::to_vec(record).map_err(|_| "cannot encode session data")?;
                size += bytes.len() as u64;
                if size > limit {
                    return Err("session data exceeds size limit".into());
                }
                let file = Uuid::new_v4();
                let mut out = create_new_private(&self.part(file))?;
                created.push(file);
                out.write_all(&bytes)
                    .and_then(|()| out.sync_all())
                    .map_err(|_| "cannot write session record")?;
                next.parts.insert(
                    id.clone(),
                    Part {
                        file,
                        bytes: bytes.len() as u64,
                    },
                );
            }
            let bytes = serde_json::to_vec(&next).map_err(|_| "cannot encode session index")?;
            if bytes.len() as u64 > MAX_FILE_SIZE {
                return Err("session index exceeds size limit".into());
            }
            if !created.is_empty() {
                sync_dir(&self.dir).map_err(|_| "cannot sync session records")?;
            }
            self.publish(&bytes)
        })();
        let garbage = match &result {
            Ok(()) => {
                self.index = next.parts;
                obsolete
            }
            Err(e) if !e.uncertain => created,
            Err(_) => return result,
        };
        for file in garbage {
            let _ = fs::remove_file(self.part(file));
        }
        result
    }
}

#[test]
fn quota_failure_does_not_replace_other_records_or_block_cleanup() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("jaine-quota-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let (mut disk, _) = Disk::open(&data).unwrap();
    let (a, b) = ("a".to_owned(), "b".to_owned());
    let record = SessionRecord::new();
    disk.commit(vec![], vec![(&a, &record), (&b, &record)], MAX_FILE_SIZE)
        .unwrap();
    let original = disk.index[&a].file;
    let err = disk.commit(vec![], vec![(&a, &record)], 1).unwrap_err();
    assert!(!err.uncertain);
    disk.commit(vec![b.clone()], vec![], MAX_FILE_SIZE).unwrap();
    assert_eq!(disk.index[&a].file, original);
    disk.fail_after_swap = true;
    let err = disk
        .commit(vec![], vec![(&a, &record)], MAX_FILE_SIZE)
        .unwrap_err();
    assert!(err.uncertain);
    assert!(disk.part(original).exists());
    drop(disk);
    let (disk, records) = Disk::open(&data).unwrap();
    assert!(records.contains_key(&a) && !records.contains_key(&b));
    assert_ne!(disk.index[&a].file, original);
    assert!(!disk.part(original).exists());
    drop(disk);
    fs::remove_dir_all(root).unwrap();
}
