//! Writing a session while it is being recorded.

use std::{collections::HashMap, io::Write, path::PathBuf};

use demonstral_engine::{
    Action, Change, Event, EventSequence, Incomplete, Interruption, Lifecycle, SessionAction,
    SessionState, Shot, WindowContext,
};
use demonstral_model::{AssetId, EventId};
use sha2::{Digest, Sha256};

use crate::{
    ASSETS_DIR,
    document::{SessionRecord, add_recorded_steps, read_workflow, write_workflow},
    error::{Error, Result, While},
    files,
    journal::{Asset, JOURNAL_FILE, Journal, JournalWriter, Record},
};

/// The only way to add events to a session. Holds the session's lock, so there is at
/// most one per session across all processes.
///
/// Every method syncs to disk, so call it away from input callbacks and the UI thread.
/// If saving fails, the recording ends as interrupted and accepts nothing more.
/// Dropping it without `finish` also leaves the session interrupted.
pub struct Recording {
    dir: PathBuf,
    record: SessionRecord,
    journal: JournalWriter,
    events: EventSequence,
    last_asset: u64,
    /// The assets saved from shots, by a hash of their size and pixels.
    shots: HashMap<[u8; 32], AssetId>,
}

impl Recording {
    /// Takes the lock before the session is marked as recording, so anyone who sees an
    /// active session can tell from the lock whether it is live.
    pub(crate) fn start(dir: PathBuf) -> Result<Self> {
        let journal = JournalWriter::open(&dir)?;
        let record = SessionRecord::read(&dir)?.after(SessionAction::Start)?;
        // Event IDs start at 1, so adding to earlier records would make them unreadable.
        if !journal.is_empty() {
            return Err(Error::Damaged(format!(
                "{JOURNAL_FILE} already has recorded events"
            )));
        }
        record.write(&dir)?;
        let mut recording = Self {
            dir,
            record,
            journal,
            events: EventSequence::default(),
            last_asset: 0,
            shots: HashMap::new(),
        };
        recording.save_change(SessionAction::Start, 0)?;
        Ok(recording)
    }

    pub fn state(&self) -> SessionState {
        self.record.state
    }

    /// Saves an event and returns its ID once it is durable. `at_ms` is monotonic time
    /// since the recording started.
    pub fn append(
        &mut self,
        at_ms: u64,
        action: Action,
        evidence: Vec<AssetId>,
    ) -> Result<EventId> {
        self.require_recording()?;
        self.save_event(at_ms, action, evidence)
    }

    /// Saves that the user added a window. Also possible while paused, because that is when a
    /// window outside the recording is active.
    pub fn extend_scope(&mut self, at_ms: u64, added: WindowContext) -> Result<EventId> {
        if !self.record.state.is_active() {
            return Err(Error::WrongTime(self.record.state));
        }
        self.save_event(at_ms, Action::ScopeChange { added }, Vec::new())
    }

    fn save_event(
        &mut self,
        at_ms: u64,
        action: Action,
        evidence: Vec<AssetId>,
    ) -> Result<EventId> {
        let id = self.events.next_id();
        let saved = self.journal.append(&Record::Event(Event {
            id,
            at_ms,
            action,
            evidence,
        }));
        self.stop_on_failure(saved.doing("save an event"))?;
        Ok(id)
    }

    /// Saves a PNG and returns its ID, for use as an event's evidence.
    pub fn save_image(&mut self, png: &[u8]) -> Result<AssetId> {
        self.require_recording()?;
        self.last_asset += 1;
        let id = AssetId(self.last_asset);
        let path = format!("{ASSETS_DIR}/{id}.png");
        let file = self.dir.join(&path);
        let saved = files::create_private_file(&file)
            .and_then(|mut file| {
                file.write_all(png)?;
                file.sync_all()
            })
            .and_then(|()| files::sync_dir(&self.dir.join(ASSETS_DIR)))
            .and_then(|()| self.journal.append(&Record::Asset(Asset { id, path })));
        if saved.is_err() {
            // The journal does not mention it, so nothing would ever remove it.
            let _ = std::fs::remove_file(&file);
        }
        self.stop_on_failure(saved.doing("save an image"))?;
        Ok(id)
    }

    /// Saves a shot as a PNG and returns its ID. If the same image was saved before, that one
    /// is used again. Encoding can take a while.
    pub fn save_shot(&mut self, shot: &Shot) -> Result<AssetId> {
        let mut hash = Sha256::new();
        hash.update(shot.width.to_le_bytes());
        hash.update(shot.height.to_le_bytes());
        hash.update(&shot.pixels);
        let hash = hash.finalize().into();
        if let Some(id) = self.shots.get(&hash) {
            return Ok(*id);
        }
        let encoded = encode(shot).map_err(std::io::Error::other);
        let png = self.stop_on_failure(encoded.doing("save an image"))?;
        let id = self.save_image(&png)?;
        self.shots.insert(hash, id);
        Ok(id)
    }

    /// Saves that something may be missing. Also possible while paused, because that can be
    /// when it is noticed.
    pub fn mark_incomplete(&mut self, incomplete: Incomplete) -> Result<()> {
        if !self.record.state.is_active() {
            return Err(Error::WrongTime(self.record.state));
        }
        let saved = self.journal.append(&Record::Incomplete(incomplete));
        self.stop_on_failure(saved.doing("save the recording's timing"))
    }

    /// Pauses, suspends, resumes or stops, and saves when that happened. An action that is
    /// not allowed changes nothing.
    pub fn transition(&mut self, action: SessionAction, at_ms: u64) -> Result<()> {
        let next = self.record.after(action)?;
        self.save_change(action, at_ms)?;
        let saved = next.write(&self.dir);
        self.stop_on_failure(saved)?;
        self.record = next;
        Ok(())
    }

    /// Stops recording, turns what was recorded into steps and leaves the session ready for
    /// review.
    pub fn finish(mut self, at_ms: u64) -> Result<()> {
        if self.record.state != SessionState::Stopping {
            self.transition(SessionAction::Stop, at_ms)?;
        }
        let saved = self.save_steps();
        self.stop_on_failure(saved)?;
        self.transition(SessionAction::FinishStopping, at_ms)
    }

    fn save_steps(&self) -> Result<()> {
        let events = Journal::read(&self.dir, false)?.events;
        if events.is_empty() {
            return Ok(());
        }
        let mut workflow = read_workflow(&self.dir)?;
        add_recorded_steps(&mut workflow, &events);
        write_workflow(&self.dir, &workflow)
    }

    fn save_change(&mut self, action: SessionAction, at_ms: u64) -> Result<()> {
        let Some(change) = Change::from_action(action) else {
            return Ok(());
        };
        let saved = self
            .journal
            .append(&Record::Lifecycle(Lifecycle { at_ms, change }));
        self.stop_on_failure(saved.doing("save the recording's timing"))
    }

    fn require_recording(&self) -> Result<()> {
        match self.record.state {
            SessionState::Recording => Ok(()),
            state => Err(Error::WrongTime(state)),
        }
    }

    fn stop_on_failure<T>(&mut self, saved: Result<T>) -> Result<T> {
        if saved.is_err()
            && let Ok(interrupted) = self
                .record
                .after(SessionAction::Interrupt(Interruption::StorageFailure))
        {
            // The disk may refuse this as well. The session is then found to be
            // interrupted when it is next read, because nobody holds its lock.
            let _ = interrupted.write(&self.dir);
            self.record = interrupted;
        }
        saved
    }
}

/// A PNG with nothing in it but the pixels and what is needed to show them.
fn encode(shot: &Shot) -> std::result::Result<Vec<u8>, png::EncodingError> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, shot.width, shot.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::RelativeColorimetric);
    // Pixels stay in memory until this is done.
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&shot.pixels)?;
    writer.finish()?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use std::{
        fs::{self, Permissions},
        io,
        os::unix::fs::PermissionsExt,
    };

    use demonstral_engine::{Mapping, Scope, ScreenPoint};

    use super::*;
    use crate::{SessionStore, journal::Sink, tests::ready_session};

    /// A disk with room for `free` more bytes.
    struct FullDisk {
        sink: Box<dyn Sink>,
        free: usize,
        can_truncate: bool,
    }

    impl Sink for FullDisk {
        fn write_durably(&mut self, bytes: &[u8]) -> io::Result<()> {
            let fits = bytes.len().min(self.free);
            self.free -= fits;
            self.sink.write_durably(&bytes[..fits])?;
            if fits < bytes.len() {
                return Err(io::ErrorKind::StorageFull.into());
            }
            Ok(())
        }

        fn truncate(&mut self, length: u64) -> io::Result<()> {
            if !self.can_truncate {
                return Err(io::ErrorKind::StorageFull.into());
            }
            self.sink.truncate(length)
        }
    }

    fn checkpoint() -> Action {
        Action::Checkpoint { label: None }
    }

    #[test]
    fn a_full_disk_stops_the_recording_and_keeps_what_was_saved() {
        for can_truncate in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let store = SessionStore::new(root.path());
            let id = ready_session(&store);
            let mut recording = store.start_recording(id).unwrap();
            recording.journal.wrap(|sink| {
                Box::new(FullDisk {
                    sink,
                    free: 1000,
                    can_truncate,
                })
            });

            let mut saved = Vec::new();
            let error = loop {
                match recording.append(saved.len() as u64, checkpoint(), vec![]) {
                    Ok(event) => saved.push(event),
                    Err(error) => break error,
                }
            };
            assert!(
                matches!(&error, Error::Io(_, e) if e.kind() == io::ErrorKind::StorageFull),
                "{error:?}"
            );
            assert!(saved.len() > 1);
            assert_eq!(recording.state(), SessionState::Interrupted);
            // Nothing more is accepted, even if space has been freed since.
            let stopped = Error::WrongTime(SessionState::Interrupted).to_string();
            let append = recording.append(99, checkpoint(), vec![]);
            assert_eq!(append.unwrap_err().to_string(), stopped);
            assert_eq!(
                recording.save_image(b"png").unwrap_err().to_string(),
                stopped
            );
            assert!(recording.transition(SessionAction::Resume, 99).is_err());
            drop(recording);

            let session = store.open(id).unwrap();
            let events: Vec<_> = session.journal.events.iter().map(|e| e.id).collect();
            assert_eq!(events, saved);
            assert_eq!(session.journal.ignored_last_record, !can_truncate);
            assert_eq!(session.summary.state, SessionState::Interrupted);
            assert_eq!(
                session.summary.interruption,
                Some(Interruption::StorageFailure)
            );
        }
    }

    #[test]
    fn an_image_that_cannot_be_written_stops_the_recording() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = ready_session(&store);
        let mut recording = store.start_recording(id).unwrap();
        let event = recording.append(1, checkpoint(), vec![]).unwrap();

        let assets = recording.dir.join(ASSETS_DIR);
        fs::set_permissions(&assets, Permissions::from_mode(0o500)).unwrap();
        assert!(matches!(recording.save_image(b"png"), Err(Error::Io(..))));
        fs::set_permissions(&assets, Permissions::from_mode(0o700)).unwrap();

        assert!(recording.append(2, checkpoint(), vec![]).is_err());
        drop(recording);
        let session = store.open(id).unwrap();
        assert_eq!(session.journal.events[0].id, event);
        assert_eq!(session.summary.state, SessionState::Interrupted);
    }

    #[test]
    fn a_state_change_that_cannot_be_saved_stops_the_recording() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = ready_session(&store);
        let mut recording = store.start_recording(id).unwrap();
        recording.append(1, checkpoint(), vec![]).unwrap();

        let dir = recording.dir.clone();
        fs::set_permissions(&dir, Permissions::from_mode(0o500)).unwrap();
        assert!(recording.transition(SessionAction::Pause, 2).is_err());
        assert!(recording.append(2, checkpoint(), vec![]).is_err());
        drop(recording);

        // Not even the interruption could be written, but it is recognised and the saved
        // event is readable, both while the folder is still unwritable and afterwards.
        for (mode, saved_state) in [
            (0o500, SessionState::Recording),
            (0o700, SessionState::Interrupted),
        ] {
            fs::set_permissions(&dir, Permissions::from_mode(mode)).unwrap();
            let session = store.open(id).unwrap();
            assert_eq!(session.journal.events.len(), 1);
            assert_eq!(session.summary.state, SessionState::Interrupted);
            assert_eq!(SessionRecord::read(&dir).unwrap().state, saved_state);
        }
    }

    #[test]
    fn identical_images_share_one_file_that_holds_nothing_but_pixels() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = ready_session(&store);
        let mut recording = store.start_recording(id).unwrap();
        let shot = |width, height, shows| Shot {
            scope: Scope::Window(1),
            width,
            height,
            mapping: Mapping {
                origin: ScreenPoint { x: 0.0, y: 0.0 },
                scale: 1.0,
            },
            window: ScreenPoint { x: 0.0, y: 0.0 },
            pixels: [shows, 20, 30, 128].repeat(6),
        };
        let first = recording.save_shot(&shot(3, 2, 10)).unwrap();
        // The same pixels, but another shape or another colour.
        assert_ne!(recording.save_shot(&shot(2, 3, 10)).unwrap(), first);
        assert_ne!(recording.save_shot(&shot(3, 2, 11)).unwrap(), first);
        // Where it was taken is not part of the image.
        let mut moved = shot(3, 2, 10);
        moved.mapping.origin.x = -500.0;
        assert_eq!(recording.save_shot(&moved).unwrap(), first);

        let assets = recording.dir.join(ASSETS_DIR);
        assert_eq!(fs::read_dir(&assets).unwrap().count(), 3);
        let file = fs::read(assets.join("asset-001.png")).unwrap();
        let decoder = png::Decoder::new(io::Cursor::new(&file));
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(pixels, shot(3, 2, 10).pixels);

        let mut chunks = Vec::new();
        let mut rest = &file[8..];
        while !rest.is_empty() {
            let length = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            chunks.push(String::from_utf8(rest[4..8].to_vec()).unwrap());
            rest = &rest[length + 12..];
        }
        let known = ["IHDR", "sRGB", "gAMA", "cHRM", "IDAT", "IEND"];
        assert!(
            chunks.iter().all(|chunk| known.contains(&&**chunk)),
            "{chunks:?}"
        );
    }
}
