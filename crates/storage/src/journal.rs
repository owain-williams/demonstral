//! The capture journal, `journal.jsonl`: one JSON record per line, in order.
//!
//! A record counts as saved once its whole line, including the newline, is on disk.

use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};

use demonstral_engine::{Event, Gap, Incomplete, Lifecycle, gaps};
use demonstral_model::{AssetId, EventId};
use serde::{Deserialize, Serialize};

use crate::{
    error::{Error, Result, While},
    files,
};

pub const JOURNAL_FILE: &str = "journal.jsonl";

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "record", rename_all = "camelCase")]
pub enum Record {
    Lifecycle(Lifecycle),
    Event(Event),
    Asset(Asset),
    Incomplete(Incomplete),
}

/// A captured file, saved before the journal mentions it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub id: AssetId,
    /// Relative to the session folder.
    pub path: String,
}

/// Everything read back from a journal.
#[derive(Debug, Default)]
pub struct Journal {
    /// Empty for a session recorded before these were kept.
    pub lifecycle: Vec<Lifecycle>,
    pub events: Vec<Event>,
    pub assets: Vec<Asset>,
    /// Where interactions may be missing, in the order this was noticed.
    pub incomplete: Vec<Incomplete>,
    /// The last record was cut short, so it was ignored.
    pub ignored_last_record: bool,
}

impl Journal {
    /// Reads the journal without changing it. `may_be_cut_short` says whether recording
    /// ended unexpectedly; otherwise an incomplete last record is damage.
    pub fn read(dir: &Path, may_be_cut_short: bool) -> Result<Self> {
        let bytes = match fs::read(dir.join(JOURNAL_FILE)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(Error::Damaged(format!("{JOURNAL_FILE} is missing")));
            }
            result => result.doing("read the recorded events")?,
        };
        let mut journal = Self::default();
        let mut lines = bytes
            .split_inclusive(|byte| *byte == b'\n')
            .enumerate()
            .peekable();
        while let Some((index, line)) = lines.next() {
            let is_last = lines.peek().is_none();
            let record = line
                .strip_suffix(b"\n")
                .and_then(|line| serde_json::from_slice(line).ok());
            match record {
                Some(record) => journal.accept(record, index + 1)?,
                None if is_last && may_be_cut_short => journal.ignored_last_record = true,
                None => return Err(damaged(index + 1, "is not readable")),
            }
        }
        Ok(journal)
    }

    fn accept(&mut self, record: Record, line: usize) -> Result<()> {
        match record {
            Record::Lifecycle(entry) => {
                if self
                    .lifecycle
                    .last()
                    .is_some_and(|last| last.at_ms > entry.at_ms)
                {
                    return Err(damaged(line, "is out of order"));
                }
                self.lifecycle.push(entry);
            }
            Record::Event(event) => {
                if self.events.last().is_some_and(|last| last.id >= event.id) {
                    return Err(damaged(line, "is out of order"));
                }
                self.events.push(event);
            }
            Record::Asset(asset) => {
                if self.assets.last().is_some_and(|last| last.id >= asset.id) {
                    return Err(damaged(line, "is out of order"));
                }
                // Never follow a path out of the session folder.
                let is_inside = !asset.path.is_empty()
                    && Path::new(&asset.path)
                        .components()
                        .all(|part| matches!(part, Component::Normal(_)));
                if !is_inside {
                    return Err(damaged(line, "refers to a file outside the session"));
                }
                self.assets.push(asset);
            }
            Record::Incomplete(incomplete) => self.incomplete.push(incomplete),
        }
        Ok(())
    }

    /// The stretches in which recording was paused.
    pub fn gaps(&self) -> Vec<Gap> {
        gaps(&self.lifecycle)
    }

    /// The assets that would no longer be used without these events.
    pub(crate) fn assets_only_in(&self, events: &[EventId]) -> Vec<Asset> {
        let (deleted, kept): (Vec<_>, Vec<_>) = self
            .events
            .iter()
            .partition(|event| events.contains(&event.id));
        let ids = |events: Vec<&Event>| -> HashSet<_> {
            events.into_iter().flat_map(Event::assets).collect()
        };
        let (deleted, kept) = (ids(deleted), ids(kept));
        let is_unused = |asset: &&Asset| deleted.contains(&asset.id) && !kept.contains(&asset.id);
        self.assets.iter().filter(is_unused).cloned().collect()
    }

    /// Forgets these events and the assets that only they use. Changes no file.
    pub(crate) fn forget(&mut self, events: &[EventId]) {
        let unused = self.assets_only_in(events);
        self.assets.retain(|asset| !unused.contains(asset));
        self.events.retain(|event| !events.contains(&event.id));
    }

    /// Every asset that is referred to but not on disk.
    pub fn missing_assets(&self, dir: &Path) -> Vec<MissingAsset> {
        let is_present = |id| {
            self.assets
                .binary_search_by_key(&id, |asset| asset.id)
                .is_ok_and(|index| {
                    fs::symlink_metadata(dir.join(&self.assets[index].path))
                        .is_ok_and(|metadata| metadata.is_file())
                })
        };
        let referenced = self.events.iter().flat_map(|event| &event.evidence);
        let mut ids: Vec<_> = self
            .assets
            .iter()
            .map(|asset| &asset.id)
            .chain(referenced)
            .copied()
            .collect();
        ids.sort();
        ids.dedup();
        ids.retain(|id| !is_present(*id));
        ids.into_iter()
            .map(|id| MissingAsset {
                id,
                used_by: self
                    .events
                    .iter()
                    .filter(|event| event.evidence.contains(&id))
                    .map(|event| event.id)
                    .collect(),
            })
            .collect()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct MissingAsset {
    pub id: AssetId,
    pub used_by: Vec<EventId>,
}

fn damaged(line: usize, problem: &str) -> Error {
    Error::Damaged(format!("line {line} of {JOURNAL_FILE} {problem}"))
}

/// Where journal lines are written. A trait only so that tests can fill the disk.
pub trait Sink: Send {
    /// Writes and syncs. On failure, part of `bytes` may have been written.
    fn write_durably(&mut self, bytes: &[u8]) -> io::Result<()>;
    fn truncate(&mut self, length: u64) -> io::Result<()>;
}

impl Sink for File {
    fn write_durably(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.write_all(bytes)?;
        self.sync_data()
    }

    fn truncate(&mut self, length: u64) -> io::Result<()> {
        self.set_len(length)?;
        self.sync_data()
    }
}

/// Appends records to a journal.
pub struct JournalWriter {
    sink: Box<dyn Sink>,
    /// Length of the records that are known to be saved.
    length: u64,
}

impl JournalWriter {
    /// Opens a journal for appending and locks it. The system releases the lock when
    /// the process ends for any reason, so a held lock means a live recording.
    pub fn open(dir: &Path) -> Result<Self> {
        let file = open_locked(dir, OpenOptions::new().append(true))?;
        let length = file.metadata().doing("open the recorded events")?.len();
        Ok(Self {
            sink: Box::new(file),
            length,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// Returns once the record is durable.
    pub fn append(&mut self, record: &Record) -> io::Result<()> {
        let mut line = serde_json::to_vec(record)?;
        line.push(b'\n');
        if let Err(error) = self.sink.write_durably(&line) {
            // If this fails too, the cut-short record is ignored when reading.
            let _ = self.sink.truncate(self.length);
            return Err(error);
        }
        self.length += line.len() as u64;
        Ok(())
    }

    #[cfg(test)]
    pub fn wrap(&mut self, wrap: impl FnOnce(Box<dyn Sink>) -> Box<dyn Sink>) {
        let sink = std::mem::replace(&mut self.sink, Box::new(NoSink));
        self.sink = wrap(sink);
    }
}

#[cfg(test)]
struct NoSink;

#[cfg(test)]
impl Sink for NoSink {
    fn write_durably(&mut self, _: &[u8]) -> io::Result<()> {
        unreachable!()
    }

    fn truncate(&mut self, _: u64) -> io::Result<()> {
        unreachable!()
    }
}

/// Rewrites the journal in one step without these events and assets. Every other record keeps
/// its exact bytes, including one that was cut short. The caller holds the lock of the old
/// journal, and must also hold the returned file for as long as it needs the lock.
pub fn remove_records(dir: &Path, events: &[EventId], assets: &[Asset]) -> io::Result<File> {
    let old = fs::read(dir.join(JOURNAL_FILE))?;
    let is_kept = |line: &&[u8]| match serde_json::from_slice(line) {
        Ok(Record::Event(event)) => !events.contains(&event.id),
        Ok(Record::Asset(asset)) => !assets.contains(&asset),
        _ => true,
    };
    let lines = old.split_inclusive(|byte| *byte == b'\n');
    let new = lines.filter(is_kept).collect::<Vec<_>>().concat();
    files::replace_locked(dir, JOURNAL_FILE, &new)
}

/// Opens and locks a session's journal.
pub fn open_locked(dir: &Path, options: &OpenOptions) -> Result<File> {
    const DOING: &str = "open the recorded events";
    let path = dir.join(JOURNAL_FILE);
    loop {
        let file = options.open(&path).doing(DOING)?;
        lock(&file)?;
        // Deleting a step may have replaced the file in between. The lock of the old one is
        // worth nothing.
        let held = file.metadata().doing(DOING)?;
        let current = fs::metadata(&path).doing(DOING)?;
        if (held.dev(), held.ino()) == (current.dev(), current.ino()) {
            return Ok(file);
        }
    }
}

/// Locks a journal, or fails with `InUse` if a recording or another change
/// holds it.
pub fn lock(file: &File) -> Result<()> {
    match file.try_lock() {
        Ok(()) => Ok(()),
        Err(fs::TryLockError::WouldBlock) => Err(Error::InUse),
        Err(fs::TryLockError::Error(error)) => Err(error).doing("lock the recorded events"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = r#"{"record":"event","id":"event-001","atMs":5,"action":{"kind":"checkpoint","label":null},"evidence":[]}"#;

    fn read(text: &str, may_be_cut_short: bool) -> Result<Journal> {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(JOURNAL_FILE), text).unwrap();
        Journal::read(dir.path(), may_be_cut_short)
    }

    fn problem(text: &str, may_be_cut_short: bool) -> String {
        read(text, may_be_cut_short).unwrap_err().to_string()
    }

    #[test]
    fn a_cut_short_last_record_is_ignored_only_after_an_interruption() {
        // Whole JSON without its newline was never reported as saved either.
        let two = ONE.replace("001", "002");
        for tail in [&two[..20], &two, "\0\0\0\n"] {
            let text = format!("{ONE}\n{tail}");
            let journal = read(&text, true).unwrap();
            assert_eq!(journal.events.len(), 1);
            assert!(journal.ignored_last_record);
            assert!(problem(&text, false).contains("line 2"));
        }
    }

    #[test]
    fn damage_before_the_last_record_is_never_ignored() {
        assert!(problem(&format!("{{\n{ONE}\n"), true).contains("line 1"));
        assert!(problem(&format!("{ONE}\n{ONE}\n"), true).contains("out of order"));
    }

    #[test]
    fn asset_paths_cannot_leave_the_session() {
        for path in ["/etc/passwd", "../other/asset.png", "assets/../../x", ""] {
            let line = format!(r#"{{"record":"asset","id":"asset-001","path":"{path}"}}"#);
            assert!(
                problem(&format!("{line}\n"), true).contains("outside"),
                "{path}"
            );
        }
    }

    #[test]
    fn error_messages_do_not_quote_the_journal() {
        let text = ONE.replace("5", r#""my secret""#);
        assert!(!problem(&format!("{text}\n"), false).contains("secret"));
    }
}
