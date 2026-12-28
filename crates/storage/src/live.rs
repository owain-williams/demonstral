//! A recording in progress, as the recorder panel and capture use it.

use std::{
    collections::VecDeque,
    fmt,
    sync::{Mutex, MutexGuard},
    time::Instant,
};

use demonstral_engine::{
    Action, Gate, Interruption, Interval, InvalidTransition, NotRecording, SessionAction,
    SessionState,
};

use crate::{Error, Recording};

/// Observations that may wait to be saved. Beyond this, more are refused.
const QUEUE: usize = 64;

/// An interaction and its evidence, on the way to being saved.
#[derive(Debug)]
pub struct Observation {
    /// Taken from `LiveRecording::interval` before looking at anything.
    pub during: Interval,
    /// Time since the recording started.
    pub at_ms: u64,
    pub action: Action,
    /// PNG files.
    pub images: Vec<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub state: SessionState,
    /// Time since the start, including pauses.
    pub elapsed_ms: u64,
    /// Time spent recording, without pauses.
    pub active_ms: u64,
    /// Interactions that are saved.
    pub steps: usize,
    /// Why the recording could not be saved.
    pub problem: Option<String>,
}

/// Splits a recording in two. State changes and refusals happen in memory, in the call
/// that asks for them. Writing is left to `save`, which works through a queue in order.
///
/// Only `save` waits for the disk; everything else is safe on the UI thread. Call `save`
/// in the background after every accepted change or observation. Dropping this without
/// stopping leaves the session interrupted.
pub struct LiveRecording {
    started: Instant,
    live: Mutex<Live>,
    /// `None` once the recording has ended. Never wait for this while holding `live`.
    writer: Mutex<Option<Recording>>,
}

struct Live {
    gate: Gate,
    queue: VecDeque<Entry>,
    steps: usize,
    problem: Option<String>,
}

enum Entry {
    /// Something the user did to the recording, so there are few of these.
    Change(SessionAction, u64),
    Observation(Observation),
}

impl LiveRecording {
    /// `now` is the start of the recording's clock.
    pub fn new(recording: Recording, now: Instant) -> Self {
        Self {
            started: now,
            live: Mutex::new(Live {
                gate: Gate::open(),
                queue: VecDeque::new(),
                steps: 0,
                problem: None,
            }),
            writer: Mutex::new(Some(recording)),
        }
    }

    pub fn status(&self, now: Instant) -> Status {
        let now = self.ms(now);
        let live = self.live();
        Status {
            state: live.gate.state(),
            elapsed_ms: live.gate.elapsed_ms(now),
            active_ms: live.gate.active_ms(now),
            steps: live.steps,
            problem: live.problem.clone(),
        }
    }

    /// The current stretch of recording. `None` when nothing may be observed.
    pub fn interval(&self) -> Option<Interval> {
        self.live().gate.interval()
    }

    pub fn pause(&self, now: Instant) -> Result<(), InvalidTransition> {
        self.change(SessionAction::Pause, now)
    }

    pub fn resume(&self, now: Instant) -> Result<(), InvalidTransition> {
        self.change(SessionAction::Resume, now)
    }

    pub fn stop(&self, now: Instant) -> Result<(), InvalidTransition> {
        self.change(SessionAction::Stop, now)
    }

    fn change(&self, action: SessionAction, now: Instant) -> Result<(), InvalidTransition> {
        let mut live = self.live();
        let at_ms = live.gate.apply(action, self.ms(now))?;
        live.queue.push_back(Entry::Change(action, at_ms));
        Ok(())
    }

    /// Accepts an observation for saving, or drops it for good.
    pub fn offer(&self, observation: Observation) -> Result<(), Refused> {
        let mut live = self.live();
        live.gate
            .admit(observation.during)
            .map_err(|NotRecording| Refused::NotRecording)?;
        if live.queue.len() >= QUEUE {
            return Err(Refused::QueueFull);
        }
        live.queue.push_back(Entry::Observation(observation));
        Ok(())
    }

    /// Saves everything that is waiting, including what another call is saving now. After
    /// a stop, the session is ready for review when this returns. If saving fails, the
    /// recording ends as interrupted.
    pub fn save(&self) {
        let mut writer = self.writer.lock().expect("saving does not panic");
        while writer.is_some() {
            let Some(entry) = self.live().queue.pop_front() else {
                return;
            };
            let is_step = matches!(entry, Entry::Observation(_));
            let saved = write(&mut writer, entry);
            let mut live = self.live();
            match saved {
                Ok(()) => {
                    live.steps += usize::from(is_step);
                    if writer.is_none() {
                        let finished = live.gate.apply(SessionAction::FinishStopping, 0);
                        debug_assert!(finished.is_ok());
                    }
                }
                Err(error) => {
                    // Releases the session, so that it can be opened for review.
                    *writer = None;
                    let interrupt = SessionAction::Interrupt(Interruption::StorageFailure);
                    let interrupted = live.gate.apply(interrupt, 0);
                    debug_assert!(interrupted.is_ok());
                    live.queue.clear();
                    live.problem = Some(error.to_string());
                }
            }
        }
    }

    fn live(&self) -> MutexGuard<'_, Live> {
        self.live.lock().expect("nothing panics while holding this")
    }

    fn ms(&self, now: Instant) -> u64 {
        let elapsed = now.saturating_duration_since(self.started).as_millis();
        u64::try_from(elapsed).unwrap_or(u64::MAX)
    }
}

/// Leaves `writer` empty if this was the end of the recording.
fn write(writer: &mut Option<Recording>, entry: Entry) -> Result<(), Error> {
    if let Entry::Change(SessionAction::Stop, at_ms) = entry {
        return writer
            .take()
            .map_or(Ok(()), |recording| recording.finish(at_ms));
    }
    let Some(recording) = writer else {
        return Ok(());
    };
    match entry {
        Entry::Change(action, at_ms) => recording.transition(action, at_ms),
        Entry::Observation(observation) => {
            let images = observation.images.iter();
            let evidence = images
                .map(|png| recording.save_image(png))
                .collect::<Result<_, Error>>()?;
            recording.append(observation.at_ms, observation.action, evidence)?;
            Ok(())
        }
    }
}

/// Why an observation was dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Recording was paused or stopped, now or since it was observed.
    NotRecording,
    /// The disk is not keeping up. What was missed has to be marked as incomplete.
    QueueFull,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotRecording => "Not recording when this was observed.",
            Self::QueueFull => "Too much is waiting to be saved.",
        })
    }
}

impl std::error::Error for Refused {}

#[cfg(test)]
mod tests {
    use std::{
        fs::{self, Permissions},
        os::unix::fs::PermissionsExt,
        path::Path,
        time::Duration,
    };

    use demonstral_engine::{Change, Gap, Lifecycle, PauseReason};

    use super::*;
    use crate::{Session, SessionId, SessionStore, tests::ready_session};

    const SECRET: &str = "synthetic-secret-4929";

    struct Fixture {
        root: tempfile::TempDir,
        store: SessionStore,
        id: SessionId,
        start: Instant,
        live: LiveRecording,
    }

    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let store = SessionStore::new(root.path());
            let id = ready_session(&store);
            let start = Instant::now();
            let live = LiveRecording::new(store.start_recording(id).unwrap(), start);
            Self {
                root,
                store,
                id,
                start,
                live,
            }
        }

        fn at(&self, ms: u64) -> Instant {
            self.start + Duration::from_millis(ms)
        }

        fn dir(&self) -> std::path::PathBuf {
            self.root.path().join(self.id.to_string())
        }

        /// Offers an event with an image, both containing `text`.
        fn offer(&self, during: Interval, at_ms: u64, text: &str) -> Result<(), Refused> {
            self.live.offer(Observation {
                during,
                at_ms,
                action: Action::Checkpoint {
                    label: Some(text.into()),
                },
                images: vec![text.into()],
            })
        }

        fn open(&self) -> Session {
            self.store.open(self.id).unwrap()
        }
    }

    fn contains(dir: &Path, text: &str) -> bool {
        fs::read_dir(dir).unwrap().any(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                return contains(&path, text);
            }
            let bytes = fs::read(path).unwrap();
            bytes
                .windows(text.len())
                .any(|part| part == text.as_bytes())
        })
    }

    #[test]
    fn a_secret_handled_while_paused_leaves_only_a_gap() {
        let test = Fixture::new();
        let first = test.live.interval().unwrap();
        test.offer(first, 500, "before").unwrap();
        test.live.pause(test.at(1000)).unwrap();
        // Work that was under way when the pause took effect, arriving during and after it.
        assert_eq!(test.live.interval(), None);
        assert_eq!(test.offer(first, 900, SECRET), Err(Refused::NotRecording));
        test.live.save();
        assert_eq!(test.offer(first, 1500, SECRET), Err(Refused::NotRecording));
        test.live.save();
        test.live.resume(test.at(4000)).unwrap();
        assert_eq!(test.offer(first, 1500, SECRET), Err(Refused::NotRecording));
        let second = test.live.interval().unwrap();
        test.offer(second, 4500, "after").unwrap();
        test.live.stop(test.at(5000)).unwrap();
        assert_eq!(test.offer(second, 4900, SECRET), Err(Refused::NotRecording));
        test.live.save();
        assert_eq!(test.offer(second, 4900, SECRET), Err(Refused::NotRecording));

        let status = test.live.status(test.at(9000));
        assert_eq!(
            status,
            Status {
                state: SessionState::Review,
                elapsed_ms: 5000,
                active_ms: 2000,
                steps: 2,
                problem: None,
            }
        );
        let session = test.open();
        assert_eq!(session.summary.state, SessionState::Review);
        assert_eq!(
            session.journal.gaps(),
            [Gap {
                start_ms: 1000,
                end_ms: Some(4000),
                reason: PauseReason::Manual,
            }]
        );
        assert_eq!(session.journal.events.len(), 2);
        assert_eq!(session.journal.assets.len(), 2);
        assert!(contains(&test.dir(), "before"), "the search works");
        assert!(!contains(&test.dir(), SECRET));
    }

    #[test]
    fn stopping_while_paused_closes_the_gap() {
        let test = Fixture::new();
        test.live.pause(test.at(10)).unwrap();
        test.live.stop(test.at(30)).unwrap();
        assert!(test.live.stop(test.at(40)).is_err());
        assert!(test.live.resume(test.at(40)).is_err());
        test.live.save();
        let journal = test.open().journal;
        let lifecycle = [
            (0, Change::Started),
            (10, Change::Paused(PauseReason::Manual)),
            (30, Change::Stopped),
        ]
        .map(|(at_ms, change)| Lifecycle { at_ms, change });
        assert_eq!(journal.lifecycle, lifecycle);
        assert_eq!(journal.gaps()[0].end_ms, Some(30));
    }

    #[test]
    fn an_abandoned_recording_keeps_its_open_gap_and_cannot_be_resumed() {
        let Fixture {
            root,
            store,
            id,
            live,
            start,
        } = Fixture::new();
        live.pause(start + Duration::from_millis(10)).unwrap();
        live.save();
        drop(live);
        let session = store.open(id).unwrap();
        assert_eq!(session.summary.state, SessionState::Interrupted);
        assert_eq!(
            session.journal.gaps(),
            [Gap {
                start_ms: 10,
                end_ms: None,
                reason: PauseReason::Manual,
            }]
        );
        assert!(store.start_recording(id).is_err());
        drop(root);
    }

    #[test]
    fn a_failed_save_ends_the_recording_and_keeps_what_was_saved() {
        let test = Fixture::new();
        let during = test.live.interval().unwrap();
        test.offer(during, 1, "saved").unwrap();
        test.live.save();

        fs::set_permissions(test.dir(), Permissions::from_mode(0o500)).unwrap();
        test.live.pause(test.at(100)).unwrap();
        test.live.resume(test.at(200)).unwrap();
        let during = test.live.interval().unwrap();
        test.offer(during, 300, SECRET).unwrap();
        test.live.save();
        fs::set_permissions(test.dir(), Permissions::from_mode(0o700)).unwrap();

        let status = test.live.status(test.at(400));
        assert_eq!(status.state, SessionState::Interrupted);
        assert_eq!(status.steps, 1);
        assert!(status.problem.unwrap().contains("save the session"));
        assert_eq!(test.live.interval(), None);
        assert_eq!(test.offer(during, 300, SECRET), Err(Refused::NotRecording));
        assert!(test.live.resume(test.at(500)).is_err());
        test.live.save();

        let session = test.open();
        assert_eq!(session.summary.state, SessionState::Interrupted);
        assert_eq!(session.journal.events.len(), 1);
        assert!(session.missing_assets.is_empty());
        assert!(!contains(&test.dir(), SECRET));
    }

    #[test]
    fn a_full_queue_refuses_observations_but_never_a_pause() {
        let test = Fixture::new();
        let during = test.live.interval().unwrap();
        for _ in 0..QUEUE {
            test.offer(during, 1, "queued").unwrap();
        }
        assert_eq!(test.offer(during, 1, "queued"), Err(Refused::QueueFull));
        test.live.pause(test.at(10)).unwrap();
        test.live.save();
        assert_eq!(test.live.status(test.at(20)).steps, QUEUE);
        assert_eq!(test.open_gaps(), 1);
    }

    impl Fixture {
        /// Reads the journal of a session that is still being recorded.
        fn open_gaps(&self) -> usize {
            let journal = crate::Journal::read(&self.dir(), false).unwrap();
            journal.gaps().len()
        }
    }
}
