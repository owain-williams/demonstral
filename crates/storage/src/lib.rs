//! Storage: durable local sessions, assets and recovery.
//!
//! ```text
//! Sessions/<session ID>/
//! ├── session.json    name, dates and state
//! ├── workflow.json   what the user authored: goal, steps and review decisions
//! ├── journal.jsonl   what was observed, in order; appended to while recording, and replaced
//! │                   only to delete a step
//! ├── assets/         captured images, named by asset ID
//! └── deletion.json   a deleted step, until everything of it is gone
//! ```
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

mod blocked_apps;
mod deletion;
mod document;
mod error;
mod files;
mod journal;
mod live;
mod lock;
mod recording;

use std::{
    cmp::Reverse,
    fmt, fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use demonstral_engine::{Interruption, SessionAction, SessionState};
use demonstral_model::{StepId, Workflow};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use deletion::{DELETION_FILE, Deletion};
use document::{SessionRecord, from_ms, to_ms};
use error::While;
use journal::JOURNAL_FILE;
use lock::Lock;

pub use blocked_apps::BlockedAppsStore;
pub use error::{Error, Result};
pub use journal::{Asset, Journal, MissingAsset};
pub use live::{LiveRecording, Observation, Press, Refused, ResumeRefused, Sample, Status};
pub use recording::Recording;

const ASSETS_DIR: &str = "assets";

/// Directory that holds every session, given the user's home directory.
/// This only names the location; it does not create it.
pub fn sessions_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Demonstral/Sessions")
}

/// Directory for what applies to every session, given the user's home directory.
pub fn settings_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Demonstral")
}

/// Stable identity of a session, and the name of its folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionId(Uuid);

impl SessionId {
    fn random() -> Self {
        Self(Uuid::new_v4())
    }

    /// Accepts only the exact text `Display` writes.
    fn parse(text: &str) -> Option<Self> {
        let id = Self(Uuid::parse_str(text).ok()?);
        (id.to_string() == text).then_some(id)
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.hyphenated().fmt(f)
    }
}

impl Serialize for SessionId {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for SessionId {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        Self::parse(&String::deserialize(deserializer)?)
            .ok_or_else(|| serde::de::Error::custom("not a session ID"))
    }
}

/// A session as shown in the library.
#[derive(Debug)]
pub struct SessionEntry {
    pub id: SessionId,
    pub modified: SystemTime,
    pub size: u64,
    /// The error explains why this session cannot be opened. Others are unaffected.
    pub summary: Result<Summary>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub name: String,
    pub state: SessionState,
    /// Set if recording ended unexpectedly, even after the session is completed.
    pub interruption: Option<Interruption>,
}

/// A session that has been read in full.
#[derive(Debug)]
pub struct Session {
    pub id: SessionId,
    pub summary: Summary,
    pub modified: SystemTime,
    pub size: u64,
    pub workflow: Workflow,
    pub journal: Journal,
    pub missing_assets: Vec<MissingAsset>,
    /// Why files of a deleted step are still on disk. The step itself is gone, and removing
    /// them is tried again whenever the session is opened or changed.
    pub cleanup_problem: Option<Error>,
}

/// What came of saving the authored steps.
#[derive(Debug)]
pub struct Saved {
    /// As in `Session`. The steps themselves are saved.
    pub cleanup_problem: Option<Error>,
}

/// The sessions in one directory. Every method reads or writes files, so call it away
/// from the UI thread.
#[derive(Clone, Debug)]
pub struct SessionStore {
    root: PathBuf,
}

impl SessionStore {
    /// Nothing is created until the first session is.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Creates a draft. A blank goal counts as none.
    pub fn create(&self, name: &str, goal: &str) -> Result<SessionId> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::NameRequired);
        }
        let goal = Some(goal.trim()).filter(|goal| !goal.is_empty());

        // The app's own folder is private too, not only the one inside it.
        if let Some(parent) = self.root.parent().filter(|parent| !parent.exists()) {
            files::create_private_dir(parent).doing("create the sessions folder")?;
        }
        files::create_private_dir(&self.root).doing("create the sessions folder")?;

        let record = SessionRecord::new(name.to_owned());
        let dir = self.dir(record.id);
        let created = files::create_private_dir(&dir.join(ASSETS_DIR))
            .and_then(|()| files::create_private_file(&dir.join(JOURNAL_FILE))?.sync_all())
            .doing("create the session")
            .and_then(|()| document::write_workflow(&dir, &Workflow::new(goal.map(str::to_owned))))
            // Last, because it is what makes the folder a session.
            .and_then(|()| record.write(&dir))
            .and_then(|()| files::sync_dir(&self.root).doing("create the session"));
        if created.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        created.map(|()| record.id)
    }

    /// Lists every session, most recently modified first, without changing any.
    pub fn list(&self) -> Result<Vec<SessionEntry>> {
        const DOING: &str = "read the sessions folder";
        let folders = match fs::read_dir(&self.root) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            result => result.doing(DOING)?,
        };
        let mut entries = Vec::new();
        for folder in folders {
            let folder = folder.doing(DOING)?;
            let is_dir = folder.file_type().doing(DOING)?.is_dir();
            // Skips files that are not ours, such as .DS_Store.
            if let Some(id) = folder.file_name().to_str().and_then(SessionId::parse)
                && is_dir
            {
                entries.push(self.entry(id));
            }
        }
        entries.sort_by_key(|entry| (Reverse(entry.modified), entry.id.0));
        Ok(entries)
    }

    fn entry(&self, id: SessionId) -> SessionEntry {
        let dir = self.dir(id);
        let record = read_record(&dir);
        let modified = match &record {
            Ok(record) => from_ms(record.modified_at_ms),
            Err(_) => last_change(&dir),
        };
        SessionEntry {
            id,
            modified,
            size: files::size_of_dir(&dir).unwrap_or_default(),
            summary: record.map(|record| summary(&record)),
        }
    }

    /// Reads a session in full. If its recording ended unexpectedly, marks it as
    /// interrupted, and if deleting a step was cut short, finishes that; both if the disk
    /// allows it. Nothing else is changed, and nothing at all if it is unreadable.
    pub fn open(&self, id: SessionId) -> Result<Session> {
        let dir = self.dir(id);
        let mut cleanup_problem = None;
        let _lock = if dir.join(DELETION_FILE).exists() {
            let lock = lock::exclusive(&dir)?;
            // Best effort: a full disk must not hide what is left.
            cleanup_problem = deletion::finish(&dir).unwrap_or_else(Some);
            lock
        } else {
            lock::shared(&dir)?
        };
        let saved = SessionRecord::read(&dir)?;
        let is_abandoned = saved.state.is_active();
        let mut record = if is_abandoned {
            interrupted(&dir, &saved)?
        } else {
            saved
        };
        let (mut workflow, mut journal) = read_contents(&dir, &record)?;
        if is_abandoned {
            // Best effort as well. If this fails, the session is recognised as interrupted
            // again the next time it is read.
            let _ = record.write(&dir);
        }
        if let Some(deletion) = deletion::pending(&dir)? {
            deletion.apply(&mut workflow, &mut journal);
            deletion.apply_to_record(&mut record);
        }
        Ok(session(&dir, &record, workflow, journal, cleanup_problem))
    }

    /// Reads a captured image, as listed in the session's journal.
    pub fn read_image(&self, id: SessionId, image: &Asset) -> Result<Vec<u8>> {
        fs::read(self.dir(id).join(&image.path)).doing("read the image")
    }

    /// Changes the state of a session that is not being recorded. An action that is not
    /// allowed changes nothing. Recording itself goes through `start_recording`.
    pub fn transition(&self, id: SessionId, action: SessionAction) -> Result<()> {
        let dir = self.dir(id);
        let (_lock, record, cleanup_problem) = lock_record(&dir)?;
        // An unfinished deletion returns an exported session to review.
        if let Some(problem) = cleanup_problem {
            return Err(problem);
        }
        let next = record.after(action)?;
        if next.state.is_active() {
            return Err(Error::WrongTime(record.state));
        }
        next.write(&dir)
    }

    /// Replaces the authored steps. Recorded events are not affected. An exported
    /// session goes back to review.
    pub fn save_workflow(&self, id: SessionId, workflow: &Workflow) -> Result<Saved> {
        let dir = self.dir(id);
        let (_lock, mut record, cleanup_problem) = lock_record(&dir)?;
        // Refuses to replace a damaged or newer document.
        document::read_workflow(&dir)?;
        if record.state == SessionState::Completed {
            record = record.after(SessionAction::Edit)?;
        }
        record.modified_at_ms = to_ms(SystemTime::now());
        // First, so that a changed session can never still be marked as exported.
        record.write(&dir)?;
        document::write_workflow(&dir, workflow)?;
        Ok(Saved { cleanup_problem })
    }

    /// Starts recording a session that is ready.
    pub fn start_recording(&self, id: SessionId) -> Result<Recording> {
        Recording::start(self.dir(id))
    }

    /// Permanently removes a session's folder, readable or not, unless it is being
    /// recorded.
    pub fn delete(&self, id: SessionId) -> Result<()> {
        let dir = self.dir(id);
        // Held until the folder is gone, so that no recording can start in it.
        let lock = lock::exclusive(&dir);
        if matches!(lock, Err(Error::InUse)) {
            return Err(Error::InUse);
        }
        fs::remove_dir_all(&dir)
            .and_then(|()| files::sync_dir(&self.root))
            .doing("delete the session")
    }

    /// Permanently removes a step, its events and the images that no other step uses, and
    /// returns what is left. If this fails or is cut short, either nothing has changed or the
    /// step is gone; files that then remain are removed later. Does nothing if there is no
    /// such step.
    pub fn delete_step(&self, id: SessionId, step: StepId) -> Result<Session> {
        let dir = self.dir(id);
        let (_lock, mut record, mut cleanup_problem) = lock_record(&dir)?;
        if matches!(record.state, SessionState::Draft | SessionState::Ready) {
            return Err(Error::WrongTime(record.state));
        }
        let (mut workflow, mut journal) = read_contents(&dir, &record)?;
        if let Some(deletion) = Deletion::new(&workflow, step) {
            // Saves an interruption that was only just noticed. It also raises the format
            // version, so that no version of Demonstral that ignores deletions opens this.
            record.write(&dir)?;
            deletion.commit(&dir)?;
            deletion.apply(&mut workflow, &mut journal);
            deletion.apply_to_record(&mut record);
            cleanup_problem = deletion::finish(&dir).unwrap_or_else(Some);
        }
        Ok(session(&dir, &record, workflow, journal, cleanup_problem))
    }

    fn dir(&self, id: SessionId) -> PathBuf {
        self.root.join(id.to_string())
    }
}

/// Reads a session's record without changing it. An abandoned recording is returned as
/// interrupted.
fn read_record(dir: &Path) -> Result<SessionRecord> {
    let mut record = SessionRecord::read(dir)?;
    if record.state.is_active() {
        let _lock = match lock::shared(dir) {
            // A live recording holds the lock.
            Err(Error::InUse) => return Ok(record),
            lock => lock?,
        };
        // The recording may have finished properly since the first read.
        record = SessionRecord::read(dir)?;
        if record.state.is_active() {
            record = interrupted(dir, &record)?;
        }
    }
    if let Ok(Some(deletion)) = deletion::pending(dir) {
        deletion.apply_to_record(&mut record);
    }
    Ok(record)
}

/// Locks a session that is not being recorded, finishes what was cut short, then reads its
/// record. Hold the lock until every change is written, so that no recording can start in
/// between. Also returns why files of a deleted step are still there, if they are.
fn lock_record(dir: &Path) -> Result<(Lock, SessionRecord, Option<Error>)> {
    let lock = lock::exclusive(dir)?;
    let cleanup_problem = deletion::finish(dir)?;
    let mut record = SessionRecord::read(dir)?;
    if record.state.is_active() {
        // A live recording would hold the lock.
        record = interrupted(dir, &record)?;
    }
    Ok((lock, record, cleanup_problem))
}

/// Reads what was authored and what was recorded, as the files have it.
fn read_contents(dir: &Path, record: &SessionRecord) -> Result<(Workflow, Journal)> {
    let mut workflow = document::read_workflow(dir)?;
    let journal = Journal::read(dir, record.interruption.is_some())?;
    // An interrupted recording had no chance to save its steps. They are saved with the
    // first change.
    document::add_recorded_steps(&mut workflow, &journal.events);
    Ok((workflow, journal))
}

/// The record of an abandoned recording, marked as interrupted.
fn interrupted(dir: &Path, record: &SessionRecord) -> Result<SessionRecord> {
    let mut interrupted = record.after(SessionAction::Interrupt(Interruption::UnexpectedExit))?;
    // The last saved event is the last change, not the moment we noticed.
    let last_event = fs::metadata(dir.join(JOURNAL_FILE))
        .and_then(|metadata| metadata.modified())
        .map_or(0, to_ms);
    interrupted.modified_at_ms = record.modified_at_ms.max(last_event);
    Ok(interrupted)
}

fn session(
    dir: &Path,
    record: &SessionRecord,
    workflow: Workflow,
    journal: Journal,
    cleanup_problem: Option<Error>,
) -> Session {
    Session {
        id: record.id,
        summary: summary(record),
        modified: from_ms(record.modified_at_ms),
        size: files::size_of_dir(dir).unwrap_or_default(),
        workflow,
        missing_assets: journal.missing_assets(dir),
        journal,
        cleanup_problem,
    }
}

fn summary(record: &SessionRecord) -> Summary {
    Summary {
        name: record.name.clone(),
        state: record.state,
        interruption: record.interruption,
    }
}

/// When a session whose own date cannot be read was last changed.
fn last_change(dir: &Path) -> SystemTime {
    let files = fs::read_dir(dir).into_iter().flatten().flatten();
    files
        .map(|file| file.path())
        .chain([dir.to_owned()])
        .filter_map(|path| fs::symlink_metadata(path).ok()?.modified().ok())
        .max()
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

#[cfg(test)]
mod tests;
