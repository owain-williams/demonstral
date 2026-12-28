//! Storage: durable local sessions, assets and recovery.
//!
//! ```text
//! Sessions/<session ID>/
//! ├── session.json    name, dates and state
//! ├── workflow.json   what the user authored: goal, steps and review decisions
//! ├── journal.jsonl   what was observed, in order; changed only to delete a step's events
//! └── assets/         captured images, named by asset ID
//! ```
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

mod blocked_apps;
mod document;
mod error;
mod files;
mod journal;
mod live;
mod recording;

use std::{
    cmp::Reverse,
    fmt,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use demonstral_engine::{Interruption, SessionAction, SessionState};
use demonstral_model::{EventId, StepId, Workflow};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use document::{SessionRecord, WorkflowDocument, from_ms, to_ms};
use error::While;
use journal::JOURNAL_FILE;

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
}

impl Session {
    /// Removes a step, the events that no other step has, and the assets that only those events
    /// use. This changes no file: pass the workflow and the returned events to
    /// `SessionStore::delete_events`.
    pub fn delete_step(&mut self, id: StepId) -> Vec<EventId> {
        let Some(step) = self.workflow.remove_step(id) else {
            return Vec::new();
        };
        let mut events = step.source_events;
        events.retain(|event| {
            let mut others = self.workflow.steps().iter();
            !others.any(|step| step.source_events.contains(event))
        });
        self.journal.forget(&events);
        self.missing_assets.retain_mut(|missing| {
            missing.used_by.retain(|event| !events.contains(event));
            let mut listed = self.journal.assets.iter();
            !missing.used_by.is_empty() || listed.any(|asset| asset.id == missing.id)
        });
        events
    }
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
            .and_then(|()| {
                let workflow = Workflow::new(goal.map(str::to_owned));
                document::write_workflow(&dir, &workflow.into())
            })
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
            Ok((record, _)) => from_ms(record.modified_at_ms),
            Err(_) => last_change(&dir),
        };
        SessionEntry {
            id,
            modified,
            size: files::size_of_dir(&dir).unwrap_or_default(),
            summary: record.map(|(record, _)| summary(&record)),
        }
    }

    /// Reads a session in full. If its recording ended unexpectedly, marks it as
    /// interrupted if the disk allows it; nothing else is changed, and nothing at all if
    /// it is unreadable. If deleting a step was cut short, finishes that in the same way.
    pub fn open(&self, id: SessionId) -> Result<Session> {
        let dir = self.dir(id);
        let (record, liveness) = read_record(&dir)?;
        if matches!(liveness, Liveness::Live) {
            return Err(Error::InUse);
        }
        // In this order, a step that is being deleted elsewhere is never shown without its
        // events.
        let mut journal = Journal::read(&dir, record.interruption.is_some())?;
        let WorkflowDocument {
            mut workflow,
            deleted_events,
        } = document::read_workflow(&dir)?;
        if !deleted_events.is_empty() {
            journal.forget(&deleted_events);
            // Best effort, because they are gone for the user either way. If this fails, it is
            // tried again the next time.
            let _ = self.finish_deletion(id);
        }
        // An interrupted recording had no chance to save its steps. They are saved with the
        // first edit.
        document::add_recorded_steps(&mut workflow, &journal.events);
        if let Liveness::Abandoned(_lock) = &liveness {
            // Best effort: a full disk must not hide what was saved. If this fails, the
            // session is recognised as interrupted again the next time it is read.
            let _ = record.write(&dir);
        }
        Ok(Session {
            id,
            summary: summary(&record),
            modified: from_ms(record.modified_at_ms),
            size: self.size(id)?,
            workflow,
            missing_assets: journal.missing_assets(&dir),
            journal,
        })
    }

    /// Reads a captured image, as listed in the session's journal.
    pub fn read_image(&self, id: SessionId, image: &Asset) -> Result<Vec<u8>> {
        fs::read(self.dir(id).join(&image.path)).doing("read the image")
    }

    /// Changes the state of a session that is not being recorded. An action that is not
    /// allowed changes nothing. Recording itself goes through `start_recording`.
    pub fn transition(&self, id: SessionId, action: SessionAction) -> Result<()> {
        let dir = self.dir(id);
        let (_lock, record) = lock_record(&dir)?;
        let next = record.after(action)?;
        if next.state.is_active() {
            return Err(Error::WrongTime(record.state));
        }
        next.write(&dir)
    }

    /// Replaces the authored steps. Recorded events are not affected. An exported
    /// session goes back to review.
    pub fn save_workflow(&self, id: SessionId, workflow: &Workflow) -> Result<()> {
        self.delete_events(id, workflow, &[])
    }

    /// Replaces the authored steps, as `save_workflow` does, and permanently removes the events
    /// of steps that were deleted from them, with the images that no other event uses.
    ///
    /// The new workflow and the deletion take effect together, when the workflow is replaced.
    /// The files are cleaned up after that. If this fails, repeat it with the same events; if
    /// it is cut short, `open` or `finish_deletion` does the rest.
    pub fn delete_events(
        &self,
        id: SessionId,
        workflow: &Workflow,
        events: &[EventId],
    ) -> Result<()> {
        let dir = self.dir(id);
        let (lock, mut record) = lock_record(&dir)?;
        // Refuses to replace a damaged or newer document.
        let mut deleted_events = document::read_workflow(&dir)?.deleted_events;
        deleted_events.extend(events);
        deleted_events.sort();
        deleted_events.dedup();
        if !events.is_empty() {
            // Refuses to rewrite a damaged journal while nothing has changed yet.
            Journal::read(&dir, record.interruption.is_some())?;
        }
        if record.state == SessionState::Completed {
            record = record.after(SessionAction::Edit)?;
        }
        record.modified_at_ms = to_ms(SystemTime::now());
        // First, so that a changed session can never still be marked as exported.
        record.write(&dir)?;
        let document = WorkflowDocument {
            workflow: workflow.clone(),
            deleted_events,
        };
        document::write_workflow(&dir, &document)?;
        if events.is_empty() {
            return Ok(());
        }
        clean_up(&dir, lock, &record, document)
    }

    /// Removes what is left of deleted steps if removing it was cut short. Returns whether there
    /// was anything.
    pub fn finish_deletion(&self, id: SessionId) -> Result<bool> {
        let dir = self.dir(id);
        if document::read_workflow(&dir)?.deleted_events.is_empty() {
            return Ok(false);
        }
        let (lock, record) = lock_record(&dir)?;
        // Someone else may have done it before the lock was taken.
        let document = document::read_workflow(&dir)?;
        clean_up(&dir, lock, &record, document)?;
        Ok(true)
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
        let _lock = match journal::open_locked(&dir, OpenOptions::new().read(true)) {
            Err(Error::InUse) => return Err(Error::InUse),
            // Without a journal, nothing can be recording.
            lock => lock.ok(),
        };
        fs::remove_dir_all(&dir)
            .and_then(|()| files::sync_dir(&self.root))
            .doing("delete the session")
    }

    /// Total size of a session's files.
    pub fn size(&self, id: SessionId) -> Result<u64> {
        files::size_of_dir(&self.dir(id)).doing("measure the session")
    }

    fn dir(&self, id: SessionId) -> PathBuf {
        self.root.join(id.to_string())
    }
}

enum Liveness {
    /// Not being recorded.
    Idle,
    /// Being recorded now.
    Live,
    /// Saved as being recorded, but nothing is recording it. While the file is held,
    /// no other part of Demonstral can change the session.
    Abandoned(File),
}

/// Reads a session's record. An abandoned recording is returned as interrupted, which
/// is not saved.
fn read_record(dir: &Path) -> Result<(SessionRecord, Liveness)> {
    let record = SessionRecord::read(dir)?;
    if !record.state.is_active() {
        return Ok((record, Liveness::Idle));
    }
    let journal = open_journal(dir)?;
    match journal.try_lock_shared() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Ok((record, Liveness::Live)),
        Err(fs::TryLockError::Error(error)) => {
            return Err(error).doing("check whether the session is being recorded");
        }
    }
    // The recording may have finished properly since the first read.
    let record = SessionRecord::read(dir)?;
    if !record.state.is_active() {
        return Ok((record, Liveness::Idle));
    }
    let interrupted = interrupted(&record, &journal)?;
    Ok((interrupted, Liveness::Abandoned(journal)))
}

/// Locks a session that is not being recorded, then reads its record. Hold the file
/// until every change is written, so that no recording can start in between.
fn lock_record(dir: &Path) -> Result<(File, SessionRecord)> {
    let journal = journal::open_locked(dir, OpenOptions::new().read(true))?;
    let mut record = SessionRecord::read(dir)?;
    if record.state.is_active() {
        // A live recording would hold the lock.
        record = interrupted(&record, &journal)?;
    }
    Ok((journal, record))
}

/// Removes the deleted events from the journal and the images only they use, then forgets about
/// them. Everything that is needed to repeat this stays until the end, so it can be cut short
/// anywhere.
fn clean_up(
    dir: &Path,
    old_lock: File,
    record: &SessionRecord,
    mut document: WorkflowDocument,
) -> Result<()> {
    const DOING: &str = "delete the step's recorded events and images";
    let events = std::mem::take(&mut document.deleted_events);
    if events.is_empty() {
        return Ok(());
    }
    let journal = Journal::read(dir, record.interruption.is_some())?;
    let assets = journal.assets_only_in(&events);
    for asset in &assets {
        files::remove(&dir.join(&asset.path)).doing(DOING)?;
    }
    if !assets.is_empty() {
        match files::sync_dir(&dir.join(ASSETS_DIR)) {
            // Then there are no images either.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            synced => synced.doing(DOING)?,
        }
    }
    let _new_lock = journal::remove_records(dir, &events, &assets).doing(DOING)?;
    document::write_workflow(dir, &document)?;
    drop(old_lock);
    Ok(())
}

fn open_journal(dir: &Path) -> Result<File> {
    File::open(dir.join(JOURNAL_FILE)).doing("open the recorded events")
}

/// The record of an abandoned recording, marked as interrupted.
fn interrupted(record: &SessionRecord, journal: &File) -> Result<SessionRecord> {
    let mut interrupted = record.after(SessionAction::Interrupt(Interruption::UnexpectedExit))?;
    // The last saved event is the last change, not the moment we noticed.
    let last_event = journal
        .metadata()
        .and_then(|metadata| metadata.modified())
        .map_or(0, to_ms);
    interrupted.modified_at_ms = record.modified_at_ms.max(last_event);
    Ok(interrupted)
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
