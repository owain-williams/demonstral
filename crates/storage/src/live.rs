//! A recording in progress, as the recorder panel and capture use it.

use std::{
    collections::VecDeque,
    fmt,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use demonstral_engine::{
    Action, Gate, Interruption, Interval, InvalidTransition, NotRecording, PauseReason,
    SessionAction, SessionState, SuspendReason,
};
use demonstral_policy::{Surroundings, risk};

use crate::{Error, Recording};

/// Observations that may wait to be saved. Beyond this, more are refused.
const QUEUE: usize = 64;
/// How long recording may go on without a new check of the surroundings.
pub const CHECK_LIMIT: Duration = Duration::from_secs(1);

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
    /// Why recording would be unsafe now, whatever the state is.
    pub risk: Option<SuspendReason>,
    /// Recording last went on by itself, rather than because the user asked.
    pub resumed_automatically: bool,
    /// Why the recording could not be saved.
    pub problem: Option<String>,
}

/// Splits a recording in two. State changes and refusals happen in memory, in the call
/// that asks for them. Writing is left to `save`, which works through a queue in order.
///
/// Only `save` waits for the disk; everything else is safe on the UI thread. Call `save`
/// in the background after every accepted change or observation. Dropping this without
/// stopping leaves the session interrupted.
///
/// Nothing is accepted until `check` has found the surroundings safe, and it has to go on
/// being called while the recording is active. It suspends the recording when they are not
/// safe. There is time between checks, so whatever observes the user has to make
/// its own as well, right before it looks.
pub struct LiveRecording {
    started: Instant,
    live: Mutex<Live>,
    /// `None` once the recording has ended. Never wait for this while holding `live`.
    writer: Mutex<Option<Recording>>,
}

struct Live {
    gate: Gate,
    /// When the newest check began, and what it found.
    checked: Option<(Instant, Option<SuspendReason>)>,
    resumed_automatically: bool,
    queue: VecDeque<Entry>,
    steps: usize,
    problem: Option<String>,
}

enum Entry {
    /// Not refused when the queue is full: losing one would misreport a gap.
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
                checked: None,
                resumed_automatically: false,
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
            risk: live.checked.and_then(|(_, risk)| risk),
            resumed_automatically: live.resumed_automatically,
            problem: live.problem.clone(),
        }
    }

    /// The current stretch of recording. `None` when nothing may be observed, which is also
    /// the case when the surroundings have not been checked lately.
    pub fn interval(&self, now: Instant) -> Option<Interval> {
        let live = self.live();
        live.is_checked(now).then(|| live.gate.interval())?
    }

    /// Suspends or resumes the recording according to what was seen around it. `began` is
    /// when looking began, and `None` means that looking failed. Returns whether anything
    /// changed.
    pub fn check(&self, seen: Option<Surroundings>, began: Instant, now: Instant) -> bool {
        let mut live = self.live();
        let action = match (live.note(seen, began), live.gate.state()) {
            (Some(risk), _) => SessionAction::Suspend(risk),
            (None, SessionState::Paused(PauseReason::Suspended(reason)))
                if reason.resumes_automatically() =>
            {
                SessionAction::Resume
            }
            (None, _) => return false,
        };
        // Refused if it is paused or over already.
        let changed = live.change(action, self.ms(now)).is_ok();
        if changed {
            live.resumed_automatically = action == SessionAction::Resume;
        }
        changed
    }

    /// Suspends the recording if checks have stopped coming. Returns whether it did.
    pub fn suspend_if_unchecked(&self, now: Instant) -> bool {
        let mut live = self.live();
        let since = live.checked.map_or(self.started, |(began, _)| began);
        if now.saturating_duration_since(since) <= CHECK_LIMIT {
            return false;
        }
        let action = SessionAction::Suspend(SuspendReason::PolicyUnavailable);
        live.gate.state() == SessionState::Recording && live.change(action, self.ms(now)).is_ok()
    }

    pub fn pause(&self, now: Instant) -> Result<(), InvalidTransition> {
        self.change(SessionAction::Pause, now)
    }

    /// Resumes because the user asked to. Takes a new check, made after that.
    ///
    /// If all that is wrong is that another window is active, a recording that the user
    /// paused goes on as soon as that is no longer so.
    pub fn resume(
        &self,
        seen: Option<Surroundings>,
        began: Instant,
        now: Instant,
    ) -> Result<(), CannotResume> {
        let mut live = self.live();
        let risk = live.note(seen, began);
        let state = live.gate.state();
        state
            .after(SessionAction::Resume)
            .map_err(CannotResume::NotPaused)?;
        let is_waiting = matches!(state, SessionState::Paused(PauseReason::Suspended(reason))
            if reason.resumes_automatically());
        if let Some(risk) = risk
            && (is_waiting || !risk.resumes_automatically())
        {
            return Err(CannotResume::Unsafe(risk));
        }
        let now = self.ms(now);
        live.change(SessionAction::Resume, now)
            .map_err(CannotResume::NotPaused)?;
        if let Some(risk) = risk {
            // In the same moment, so nothing is accepted in between.
            live.change(SessionAction::Suspend(risk), now)
                .map_err(CannotResume::NotPaused)?;
        }
        Ok(())
    }

    pub fn stop(&self, now: Instant) -> Result<(), InvalidTransition> {
        self.change(SessionAction::Stop, now)
    }

    fn change(&self, action: SessionAction, now: Instant) -> Result<(), InvalidTransition> {
        self.live().change(action, self.ms(now))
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

impl Live {
    fn change(&mut self, action: SessionAction, at_ms: u64) -> Result<(), InvalidTransition> {
        let at_ms = self.gate.apply(action, at_ms)?;
        self.queue.push_back(Entry::Change(action, at_ms));
        self.resumed_automatically = false;
        Ok(())
    }

    /// Returns the risk found by the newest check, which may be another one: checks can
    /// finish out of order.
    fn note(&mut self, seen: Option<Surroundings>, began: Instant) -> Option<SuspendReason> {
        match self.checked {
            Some((newest, risk)) if newest > began => risk,
            _ => {
                let risk = risk(seen);
                self.checked = Some((began, risk));
                risk
            }
        }
    }

    fn is_checked(&self, now: Instant) -> bool {
        self.checked
            .is_some_and(|(began, _)| now.saturating_duration_since(began) <= CHECK_LIMIT)
    }
}

/// Why pressing Resume did nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CannotResume {
    /// It is recording already, or it is over.
    NotPaused(InvalidTransition),
    Unsafe(SuspendReason),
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

    use demonstral_engine::{Change, Gap, Lifecycle};
    use demonstral_policy::{SecureFocus, WindowOwnership};

    use super::*;
    use crate::{Session, SessionId, SessionStore, tests::ready_session};

    const SECRET: &str = "synthetic-secret-4929";

    const SAFE: Surroundings = Surroundings {
        has_permissions: true,
        window_exists: true,
        active_window: WindowOwnership::Selected,
        secure_focus: SecureFocus::No,
        secure_input: false,
    };
    const AWAY: Surroundings = Surroundings {
        active_window: WindowOwnership::Unselected,
        ..SAFE
    };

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

        fn check(&self, seen: Surroundings, ms: u64) -> bool {
            self.live.check(Some(seen), self.at(ms), self.at(ms))
        }

        fn resume(&self, seen: Surroundings, ms: u64) -> Result<(), CannotResume> {
            self.live.resume(Some(seen), self.at(ms), self.at(ms))
        }

        /// The current stretch of recording, after finding that all is well.
        fn interval(&self, ms: u64) -> Option<Interval> {
            self.check(SAFE, ms);
            self.live.interval(self.at(ms))
        }

        fn state(&self) -> SessionState {
            self.live.status(self.at(0)).state
        }

        /// The gaps saved so far, of a session that is still being recorded.
        fn gaps(&self) -> Vec<Gap> {
            self.live.save();
            crate::Journal::read(&self.dir(), false).unwrap().gaps()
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
        let first = test.interval(0).unwrap();
        test.offer(first, 500, "before").unwrap();
        test.live.pause(test.at(1000)).unwrap();
        // Work that was under way when the pause took effect, arriving during and after it.
        assert_eq!(test.interval(1000), None);
        assert_eq!(test.offer(first, 900, SECRET), Err(Refused::NotRecording));
        test.live.save();
        assert_eq!(test.offer(first, 1500, SECRET), Err(Refused::NotRecording));
        test.live.save();
        test.resume(SAFE, 4000).unwrap();
        assert_eq!(test.offer(first, 1500, SECRET), Err(Refused::NotRecording));
        let second = test.interval(4000).unwrap();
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
                risk: None,
                resumed_automatically: false,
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
        assert!(test.resume(SAFE, 40).is_err());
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
        let during = test.interval(0).unwrap();
        test.offer(during, 1, "saved").unwrap();
        test.live.save();

        fs::set_permissions(test.dir(), Permissions::from_mode(0o500)).unwrap();
        test.live.pause(test.at(100)).unwrap();
        test.resume(SAFE, 200).unwrap();
        let during = test.interval(200).unwrap();
        test.offer(during, 300, SECRET).unwrap();
        test.live.save();
        fs::set_permissions(test.dir(), Permissions::from_mode(0o700)).unwrap();

        let status = test.live.status(test.at(400));
        assert_eq!(status.state, SessionState::Interrupted);
        assert_eq!(status.steps, 1);
        assert!(status.problem.unwrap().contains("save the session"));
        assert_eq!(test.interval(400), None);
        assert_eq!(test.offer(during, 300, SECRET), Err(Refused::NotRecording));
        assert!(test.resume(SAFE, 500).is_err());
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
        let during = test.interval(0).unwrap();
        for _ in 0..QUEUE {
            test.offer(during, 1, "queued").unwrap();
        }
        assert_eq!(test.offer(during, 1, "queued"), Err(Refused::QueueFull));
        test.live.pause(test.at(10)).unwrap();
        test.live.save();
        assert_eq!(test.live.status(test.at(20)).steps, QUEUE);
        assert_eq!(test.gaps().len(), 1);
    }

    fn suspended(reason: SuspendReason) -> SessionState {
        SessionState::Paused(PauseReason::Suspended(reason))
    }

    /// Every way in which the surroundings can be unsafe, with the reason for it.
    fn risks() -> [(Option<Surroundings>, SuspendReason); 8] {
        use SuspendReason as R;
        let unknown = WindowOwnership::Unknown;
        [
            (Some(AWAY), R::OutsideScope),
            (
                Some(Surroundings {
                    active_window: unknown,
                    ..SAFE
                }),
                R::UnknownWindow,
            ),
            (
                Some(Surroundings {
                    has_permissions: false,
                    ..SAFE
                }),
                R::PermissionLost,
            ),
            (
                Some(Surroundings {
                    window_exists: false,
                    ..AWAY
                }),
                R::WindowClosed,
            ),
            (
                Some(Surroundings {
                    secure_focus: SecureFocus::Yes,
                    ..SAFE
                }),
                R::SecureField,
            ),
            (
                Some(Surroundings {
                    secure_input: true,
                    ..SAFE
                }),
                R::SecureInput,
            ),
            (
                Some(Surroundings {
                    secure_focus: SecureFocus::Unknown,
                    ..SAFE
                }),
                R::PolicyUnavailable,
            ),
            (None, R::PolicyUnavailable),
        ]
    }

    #[test]
    fn every_risk_suspends_and_leaves_only_a_gap() {
        for (seen, reason) in risks() {
            let test = Fixture::new();
            let during = test.interval(0).unwrap();
            assert!(test.live.check(seen, test.at(100), test.at(100)));
            assert_eq!(test.state(), suspended(reason));
            assert_eq!(test.live.interval(test.at(100)), None);
            assert_eq!(test.offer(during, 90, SECRET), Err(Refused::NotRecording));
            // The same again is not news.
            assert!(!test.live.check(seen, test.at(200), test.at(200)));

            // Once all is well again, it goes on by itself or waits for the user.
            assert_eq!(test.check(SAFE, 300), reason.resumes_automatically());
            let status = test.live.status(test.at(300));
            assert_eq!(status.resumed_automatically, reason.resumes_automatically());
            assert_eq!(status.risk, None);
            if !reason.resumes_automatically() {
                assert_eq!(test.state(), suspended(reason));
                assert_eq!(test.resume(SAFE, 300), Ok(()));
            }
            assert_eq!(test.state(), SessionState::Recording);
            assert_eq!(test.offer(during, 90, SECRET), Err(Refused::NotRecording));
            let gap = Gap {
                start_ms: 100,
                end_ms: Some(300),
                reason: PauseReason::Suspended(reason),
            };
            assert_eq!(test.gaps(), [gap]);
            assert!(!contains(&test.dir(), SECRET));
        }
    }

    #[test]
    fn resume_is_refused_while_the_reason_still_applies() {
        for (seen, reason) in risks() {
            let test = Fixture::new();
            test.live.check(seen, test.at(100), test.at(100));
            assert_eq!(
                test.live.resume(seen, test.at(200), test.at(200)),
                Err(CannotResume::Unsafe(reason))
            );
            assert_eq!(test.state(), suspended(reason));
            assert_eq!(test.live.status(test.at(200)).risk, Some(reason));
            assert_eq!(test.gaps().len(), 1);
        }
    }

    #[test]
    fn a_manual_pause_ends_only_when_the_user_resumes() {
        for (seen, reason) in risks() {
            let test = Fixture::new();
            test.check(SAFE, 0);
            test.live.pause(test.at(100)).unwrap();
            assert!(!test.live.check(seen, test.at(200), test.at(200)));
            assert!(!test.check(SAFE, 300));
            assert_eq!(test.state(), SessionState::Paused(PauseReason::Manual));

            // A reason that needs an explicit Resume refuses this one. With the others,
            // recording waits for the chosen window, and nothing is accepted before.
            let resumed = test.live.resume(seen, test.at(400), test.at(400));
            if reason.resumes_automatically() {
                assert_eq!(resumed, Ok(()));
                assert_eq!(test.state(), suspended(reason));
                assert_eq!(test.live.interval(test.at(400)), None);
                assert!(test.check(SAFE, 500));
            } else {
                assert_eq!(resumed, Err(CannotResume::Unsafe(reason)));
                assert_eq!(test.state(), SessionState::Paused(PauseReason::Manual));
                assert_eq!(test.resume(SAFE, 500), Ok(()));
            }
            assert_eq!(test.state(), SessionState::Recording);
        }
    }

    #[test]
    fn pausing_during_a_suspension_stops_it_from_ending_by_itself() {
        let test = Fixture::new();
        test.check(AWAY, 100);
        test.live.pause(test.at(200)).unwrap();
        assert!(!test.check(SAFE, 300));
        assert_eq!(test.state(), SessionState::Paused(PauseReason::Manual));
        let reasons: Vec<_> = test.gaps().iter().map(|gap| gap.reason).collect();
        assert_eq!(
            reasons,
            [
                PauseReason::Suspended(SuspendReason::OutsideScope),
                PauseReason::Manual
            ]
        );
    }

    #[test]
    fn a_more_serious_reason_during_a_suspension_requires_resume() {
        for (seen, reason) in risks() {
            let test = Fixture::new();
            test.check(AWAY, 100);
            test.live.check(seen, test.at(200), test.at(200));
            assert_eq!(test.check(SAFE, 300), reason.resumes_automatically());
        }
    }

    #[test]
    fn a_check_that_began_earlier_does_not_undo_a_later_one() {
        let test = Fixture::new();
        test.check(AWAY, 200);
        let (early, late) = (test.at(100), test.at(300));
        assert!(!test.live.check(Some(SAFE), early, late));
        assert_eq!(
            test.live.resume(Some(SAFE), early, late),
            Err(CannotResume::Unsafe(SuspendReason::OutsideScope))
        );
    }

    #[test]
    fn nothing_is_accepted_without_a_recent_check() {
        let test = Fixture::new();
        assert_eq!(test.live.interval(test.at(0)), None);
        assert!(!test.live.suspend_if_unchecked(test.at(1000)));
        assert!(test.interval(1000).is_some());
        assert!(!test.live.suspend_if_unchecked(test.at(2000)));
        assert_eq!(test.live.interval(test.at(2001)), None);
        assert!(test.live.suspend_if_unchecked(test.at(2001)));
        assert_eq!(test.state(), suspended(SuspendReason::PolicyUnavailable));
        assert!(!test.check(SAFE, 2100));
        assert_eq!(test.resume(SAFE, 2200), Ok(()));
        test.live.pause(test.at(2300)).unwrap();
        assert!(!test.live.suspend_if_unchecked(test.at(9000)));
    }

    #[test]
    fn a_recording_that_is_over_is_never_resumed() {
        let test = Fixture::new();
        test.check(AWAY, 100);
        test.live.stop(test.at(200)).unwrap();
        assert!(!test.check(SAFE, 300));
        test.live.save();
        assert!(!test.check(SAFE, 400));
        assert!(!test.live.suspend_if_unchecked(test.at(9000)));
        assert!(matches!(
            test.resume(SAFE, 500),
            Err(CannotResume::NotPaused(_))
        ));
        assert_eq!(test.state(), SessionState::Review);
    }
}
