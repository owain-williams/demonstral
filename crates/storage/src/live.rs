//! A recording in progress, as the recorder panel and capture use it.

use std::{
    collections::VecDeque,
    fmt,
    sync::{Mutex, MutexGuard},
    time::Instant,
};

use demonstral_engine::{
    Action, Checkpoint, Chosen, Click, FinishedCheckpoint, FinishedClick, Frame, Frames, Gate,
    HumanLabel, Image, Incomplete, IncompleteCause, Interruption, Interval, InvalidTransition,
    NoImage, NotRecording, PauseReason, Scope, SessionAction, SessionState, Shot, SuspendReason,
    Target, WindowContext,
};
use demonstral_model::AssetId;
use demonstral_policy::Surroundings;

use crate::{Error, Recording};

/// Observations that may wait to be saved. Beyond this, more are refused.
const QUEUE: usize = 64;

/// How old the last check of the surroundings may be, in milliseconds. Beyond this it is
/// unknown whether recording is safe.
const CHECK_LASTS: u64 = 1000;

/// An interaction without images, on the way to being saved.
#[derive(Debug)]
pub struct Observation {
    /// Taken from `LiveRecording::interval` before looking at anything.
    pub during: Interval,
    /// Time since the recording started.
    pub at_ms: u64,
    pub action: Action,
}

/// A press of the button while recording. Whether it was a click is not known yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    during: Interval,
    at_ms: u64,
}

/// Permission to take one screenshot.
#[derive(Debug)]
pub struct Sample {
    during: Interval,
    from_ms: u64,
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
    /// Why nothing may be captured now, whatever the state is.
    pub risk: Option<SuspendReason>,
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
/// Nothing can be observed until `check` has found the surroundings safe. Call `check`
/// several times a second for as long as the recording lasts, also while it is paused, and
/// `expire` from somewhere that keeps running if the checks do not.
///
/// Screenshots are kept in memory until a click needs them. Pausing, suspending or stopping
/// drops them in the same call. A click is saved once its image from afterwards is known, and a
/// checkpoint once no earlier click can be missing, for which `settle` has to be called several
/// times a second.
pub struct LiveRecording {
    started: Instant,
    live: Mutex<Live>,
    /// `None` once the recording has ended. Never wait for this while holding `live`.
    writer: Mutex<Option<Recording>>,
}

struct Live {
    gate: Gate,
    /// What the last check found, and when that was.
    risk: Option<SuspendReason>,
    checked_at: u64,
    /// The start of each stretch in which interactions could be observed, and its end if it
    /// has ended.
    stretches: Vec<(u64, Option<u64>)>,
    frames: Frames,
    queue: VecDeque<Entry>,
    steps: usize,
    problem: Option<String>,
}

enum Entry {
    /// Made by the user or by a check, so there are few of these.
    Change(SessionAction, u64),
    Action(u64, Action),
    Click(Box<FinishedClick>),
    Checkpoint(Box<FinishedCheckpoint>),
    /// With the index of the stretch it is in.
    Incomplete(usize, Incomplete),
}

impl LiveRecording {
    /// `now` is the start of the recording's clock.
    pub fn new(recording: Recording, now: Instant) -> Self {
        Self {
            started: now,
            live: Mutex::new(Live {
                gate: Gate::open(),
                // Nothing has been checked yet.
                risk: Some(SuspendReason::PolicyUnavailable),
                checked_at: 0,
                stretches: Vec::new(),
                frames: Frames::default(),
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
            risk: live.risk_at(now),
            problem: live.problem.clone(),
        }
    }

    /// The current stretch of recording. `None` when nothing may be observed.
    pub fn interval(&self) -> Option<Interval> {
        let live = self.live();
        live.gate.interval().filter(|_| live.risk.is_none())
    }

    /// The button was pressed in, or perhaps outside, the window recorded as `scope`. Keeps the
    /// image from before that. `None` if `at` was before the current stretch of recording, even
    /// if it is only noticed now, or if nothing may be observed.
    pub fn press(&self, at: Instant, scope: Scope) -> Option<Press> {
        let at_ms = self.ms(at);
        let mut live = self.live();
        let during = live.gate.interval().filter(|_| live.risk.is_none())?;
        let began = live.open_stretch()?;
        // In the same millisecond, the order is unknown.
        if at_ms <= began {
            return None;
        }
        live.frames.press(at_ms, scope);
        Some(Press { during, at_ms })
    }

    /// The last press was not in the recorded window, or did not become a click.
    pub fn forget_press(&self) {
        self.live().frames.forget_press();
    }

    /// The window was used at `at`, so what it shows from then on is no longer the result of the
    /// click before. Returns whether there is something to save.
    pub fn next_interaction(&self, at: Instant) -> bool {
        let at_ms = self.ms(at);
        let mut live = self.live();
        live.finish_before(at_ms)
    }

    /// The user marks this moment. Keeps the last image of the window recorded as `scope`, and
    /// drops everything if nothing may be observed now. Afterwards there can be something to
    /// save, also if there was no room for the checkpoint.
    pub fn checkpoint(
        &self,
        now: Instant,
        scope: Scope,
        label: Option<HumanLabel>,
        window: WindowContext,
    ) -> Result<(), Refused> {
        let at_ms = self.ms(now);
        let mut live = self.live();
        if live.gate.interval().is_none() || live.risk_at(at_ms).is_some() {
            return Err(Refused::NotRecording);
        }
        if live.is_full() {
            live.mark_incomplete(at_ms, at_ms, IncompleteCause::QueueFull);
            return Err(Refused::QueueFull);
        }
        let finished = live.frames.checkpoint(at_ms, scope, label, window);
        live.queue_click(finished);
        Ok(())
    }

    /// Asks to take a screenshot, which starts now. `None` if nothing may be captured, or if
    /// too many images are waiting to be saved.
    pub fn start_sample(&self, now: Instant) -> Option<Sample> {
        let from_ms = self.ms(now);
        let mut live = self.live();
        let during = live
            .gate
            .interval()
            .filter(|_| live.risk_at(from_ms).is_none())?;
        live.frames
            .make_room()
            .then_some(Sample { during, from_ms })
    }

    /// Hands over the screenshot, finished at `now`, or why there is none. It is dropped if
    /// recording broke off since it was started.
    pub fn finish_sample(&self, sample: Sample, shot: Result<Shot, NoImage>, now: Instant) {
        let taken_until_ms = self.ms(now);
        let mut live = self.live();
        if live.gate.admit(sample.during).is_err() {
            return;
        }
        match shot {
            Ok(shot) => live.frames.add(Frame {
                shot,
                taken_from_ms: sample.from_ms,
                taken_until_ms,
            }),
            Err(reason) => live.frames.failed(reason),
        }
    }

    /// Completes the click that waits for its image from afterwards, if that is known by now,
    /// or the checkpoints that wait for clicks from before them.
    /// Call this only if every press so far has been passed on. Returns whether there is
    /// something to save.
    pub fn settle(&self, now: Instant) -> bool {
        let now_ms = self.ms(now);
        let mut live = self.live();
        let finished = live.frames.settle(now_ms);
        let checkpoints = live.frames.settle_checkpoints(now_ms);
        let is_finished = live.queue_click(finished);
        live.queue_checkpoints(checkpoints) || is_finished
    }

    /// Suspends or resumes as the surroundings require. Returns whether that changed
    /// anything, which then has to be saved.
    pub fn check(&self, surroundings: Surroundings, now: Instant) -> bool {
        let at_ms = self.ms(now);
        let mut live = self.live();
        live.risk = surroundings.risk();
        live.checked_at = at_ms;
        let changed = live.respond(at_ms);
        // The first check of a recording changes no state, but only now is it safe.
        if live.risk.is_none() && live.gate.interval().is_some() && live.open_stretch().is_none() {
            live.stretches.push((at_ms, None));
        }
        changed
    }

    /// Suspends if the checks have stopped coming. Returns the same as `check`.
    pub fn expire(&self, now: Instant) -> bool {
        let at_ms = self.ms(now);
        let mut live = self.live();
        live.is_stale(at_ms) && live.respond(at_ms)
    }

    pub fn pause(&self, now: Instant) -> Result<(), InvalidTransition> {
        self.change(SessionAction::Pause, now)
    }

    /// Refused while something other than being in another window stands in the way. In
    /// another window, which includes Demonstral's own, the recording changes from paused to
    /// suspended, so that it goes on once the user is back.
    pub fn resume(&self, now: Instant) -> Result<(), ResumeRefused> {
        let at_ms = self.ms(now);
        let mut live = self.live();
        let suspended = matches!(
            live.gate.state(),
            SessionState::Paused(PauseReason::Suspended(reason)) if reason.resumes_by_itself()
        );
        let risk = live.risk_at(at_ms);
        if let Some(reason) = risk
            && matches!(live.gate.state(), SessionState::Paused(_))
            && (suspended || !reason.resumes_by_itself())
        {
            return Err(ResumeRefused::Unsafe(reason));
        }
        live.change(SessionAction::Resume, at_ms)
            .map_err(ResumeRefused::NotPaused)?;
        // Still in the same call, so nothing can be observed in between.
        live.respond(at_ms);
        Ok(())
    }

    pub fn stop(&self, now: Instant) -> Result<(), InvalidTransition> {
        self.change(SessionAction::Stop, now)
    }

    fn change(&self, action: SessionAction, now: Instant) -> Result<(), InvalidTransition> {
        self.live().change(action, self.ms(now))
    }

    /// Remembers that interactions between these times may be missing. Only what
    /// falls within a stretch of recording counts, also if that stretch has ended. Returns whether there is something to save.
    pub fn mark_incomplete(&self, from: Instant, until: Instant, cause: IncompleteCause) -> bool {
        let (from, until) = (self.ms(from), self.ms(until));
        let mut live = self.live();
        let finished = live.frames.missed(from);
        let is_finished = live.queue_click(finished);
        live.mark_incomplete(from, until, cause) || is_finished
    }

    /// Accepts an observation for saving, or drops it for good. If there is no room, that
    /// moment is marked as incomplete, which then has to be saved.
    pub fn offer(&self, observation: Observation) -> Result<(), Refused> {
        let mut live = self.live();
        live.admit(observation.during, observation.at_ms)?;
        live.queue
            .push_back(Entry::Action(observation.at_ms, observation.action));
        Ok(())
    }

    /// Accepts a click, or drops it like `offer` does. It is saved once its image from
    /// afterwards is known.
    pub fn offer_click(
        &self,
        press: Press,
        released: Instant,
        window: WindowContext,
        target: Target,
    ) -> Result<(), Refused> {
        let released_ms = self.ms(released);
        let mut live = self.live();
        if let Err(refused) = live.admit(press.during, press.at_ms) {
            live.frames.forget_press();
            return Err(refused);
        }
        let finished = live.frames.click(press.at_ms, released_ms, window, target);
        for click in finished {
            live.queue_click(Some(click));
        }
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
            let is_step = matches!(
                entry,
                Entry::Action(..) | Entry::Click(_) | Entry::Checkpoint(_)
            );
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
                    live.frames.take_checkpoints(u64::MAX);
                    live.frames.end(NoImage::Stopped);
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
        if self.gate.interval().is_none() {
            if let Some((_, ended)) = self.stretches.last_mut() {
                ended.get_or_insert(at_ms);
            }
            let checkpoints = self.frames.take_checkpoints(u64::MAX);
            self.queue_checkpoints(checkpoints);
            let finished = self.frames.end(match action {
                SessionAction::Stop => NoImage::Stopped,
                _ => NoImage::Paused,
            });
            self.queue_click(finished);
        } else if self.risk.is_none() {
            self.stretches.push((at_ms, None));
        }
        self.queue.push_back(Entry::Change(action, at_ms));
        Ok(())
    }

    /// Whether something observed in `during` can still be accepted. Finishes what came before
    /// it, so that everything is saved in order.
    fn admit(&mut self, during: Interval, at_ms: u64) -> Result<(), Refused> {
        self.gate
            .admit(during)
            .map_err(|NotRecording| Refused::NotRecording)?;
        self.finish_before(at_ms);
        if self.is_full() {
            self.mark_incomplete(at_ms, at_ms, IncompleteCause::QueueFull);
            return Err(Refused::QueueFull);
        }
        Ok(())
    }

    /// The window was used at `at_ms`. Returns whether there is something to save.
    fn finish_before(&mut self, at_ms: u64) -> bool {
        let checkpoints = self.frames.take_checkpoints(at_ms);
        let is_marked = self.queue_checkpoints(checkpoints);
        let finished = self.frames.next_interaction(at_ms);
        self.queue_click(finished) || is_marked
    }

    /// Checkpoints that are not queued yet have a place too.
    fn is_full(&self) -> bool {
        self.queue.len() + self.frames.checkpoints() >= QUEUE
    }

    fn queue_checkpoints(&mut self, checkpoints: Vec<FinishedCheckpoint>) -> bool {
        let is_finished = !checkpoints.is_empty();
        let checkpoints = checkpoints.into_iter().map(Box::new);
        self.queue.extend(checkpoints.map(Entry::Checkpoint));
        is_finished
    }

    /// There is always room, because the click was admitted.
    fn queue_click(&mut self, finished: Option<FinishedClick>) -> bool {
        let is_finished = finished.is_some();
        self.queue
            .extend(finished.map(|click| Entry::Click(Box::new(click))));
        is_finished
    }

    /// When the stretch that is still going on began.
    fn open_stretch(&self) -> Option<u64> {
        let (began, ended) = *self.stretches.last()?;
        ended.is_none().then_some(began)
    }

    fn mark_incomplete(&mut self, from_ms: u64, until_ms: u64, cause: IncompleteCause) -> bool {
        let can_save = matches!(
            self.gate.state(),
            SessionState::Recording | SessionState::Paused(_)
        );
        if !can_save {
            return false;
        }
        let mut is_marked = false;
        for (index, &(began, ended)) in self.stretches.iter().enumerate() {
            let start_ms = from_ms.max(began);
            let end_ms = until_ms.min(ended.unwrap_or(u64::MAX));
            // What happened in the millisecond in which a stretch began is not part of it.
            if start_ms > end_ms || end_ms == began {
                continue;
            }
            is_marked = true;
            // Keeps the queue short however much is missed, without ever covering a pause.
            let waiting = self.queue.iter_mut().find_map(|entry| match entry {
                Entry::Incomplete(stretch, part) if *stretch == index && part.cause == cause => {
                    Some(part)
                }
                _ => None,
            });
            if let Some(part) = waiting {
                part.start_ms = part.start_ms.min(start_ms);
                part.end_ms = part.end_ms.max(end_ms);
            } else {
                let part = Incomplete {
                    start_ms,
                    end_ms,
                    cause,
                };
                self.queue.push_back(Entry::Incomplete(index, part));
            }
        }
        is_marked
    }

    fn is_stale(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.checked_at) > CHECK_LASTS
    }

    /// Why nothing may be captured now.
    fn risk_at(&self, now_ms: u64) -> Option<SuspendReason> {
        if self.is_stale(now_ms) {
            Some(SuspendReason::PolicyUnavailable)
        } else {
            self.risk
        }
    }

    /// Suspends or resumes if the state no longer fits the risk. Returns whether it did.
    fn respond(&mut self, now_ms: u64) -> bool {
        let response = self.gate.state().response_to(self.risk_at(now_ms));
        response.is_some_and(|action| self.change(action, now_ms).is_ok())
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
        Entry::Incomplete(_, incomplete) => recording.mark_incomplete(incomplete),
        Entry::Action(at_ms, action) => recording.append(at_ms, action, Vec::new()).map(drop),
        Entry::Click(click) => {
            let before = save_image(recording, click.before)?;
            let after = save_image(recording, click.after)?;
            let mut evidence: Vec<AssetId> = [before, after]
                .iter()
                .filter_map(|image| Some(image.screenshot()?.asset))
                .collect();
            evidence.dedup();
            let action = Action::Click(Box::new(Click {
                window: click.window,
                target: click.target,
                before,
                after,
            }));
            recording.append(click.at_ms, action, evidence).map(drop)
        }
        Entry::Checkpoint(checkpoint) => {
            let image = save_image(recording, checkpoint.image)?;
            let evidence = image.screenshot().map(|screenshot| screenshot.asset);
            let action = Action::Checkpoint(Box::new(Checkpoint {
                label: checkpoint.label,
                window: checkpoint.window,
                image,
            }));
            let evidence = Vec::from_iter(evidence);
            recording
                .append(checkpoint.at_ms, action, evidence)
                .map(drop)
        }
    }
}

/// Drops the pixels once they are saved.
fn save_image(recording: &mut Recording, chosen: Chosen) -> Result<Image, Error> {
    Ok(match chosen {
        Chosen::Captured(frame) => {
            Image::Captured(frame.screenshot(recording.save_shot(&frame.shot)?))
        }
        Chosen::DidNotSettle(frame) => {
            Image::DidNotSettle(frame.screenshot(recording.save_shot(&frame.shot)?))
        }
        Chosen::Unavailable(reason) => Image::Unavailable(reason),
    })
}

/// Why recording did not resume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResumeRefused {
    /// This still applies.
    Unsafe(SuspendReason),
    NotPaused(InvalidTransition),
}

/// Why an observation was dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Recording was paused or stopped, now or since it was observed.
    NotRecording,
    /// The disk is not keeping up. The moment is marked as incomplete instead.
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

    use demonstral_engine::{
        Change, Gap, Lifecycle, Mapping, Point, ScreenPoint, Screenshot, SecureFieldCheck,
    };
    use demonstral_policy::{Focus, WindowOwnership};

    use super::*;
    use crate::{
        Session, SessionId, SessionStore,
        tests::{checkpoint, ready_session},
    };

    const SECRET: &str = "synthetic-secret-4929";
    const WINDOW: Scope = Scope::Window(1);
    const SAFE: Surroundings = Surroundings::SAFE;
    const AWAY: Surroundings = Surroundings {
        active: WindowOwnership::Unselected,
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
            live.check(SAFE, start);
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

        /// Offers an event containing `text`.
        fn offer(&self, during: Interval, at_ms: u64, text: &str) -> Result<(), Refused> {
            self.live.offer(Observation {
                during,
                at_ms,
                action: checkpoint(text),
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
        test.live.check(SAFE, test.at(4000));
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
                risk: Some(SuspendReason::PolicyUnavailable),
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
        for at_ms in [2, 7] {
            let refused = test.offer(during, at_ms, SECRET);
            assert_eq!(refused, Err(Refused::QueueFull));
        }
        test.live.pause(test.at(10)).unwrap();
        test.live.save();
        assert_eq!(test.live.status(test.at(20)).steps, QUEUE);
        // While it is still being recorded.
        let journal = crate::Journal::read(&test.dir(), false).unwrap();
        assert_eq!(journal.gaps().len(), 1);
        assert_eq!(journal.events.len(), QUEUE);
        let missed = Incomplete {
            start_ms: 2,
            end_ms: 7,
            cause: IncompleteCause::QueueFull,
        };
        assert_eq!(journal.incomplete, [missed]);
        assert!(!contains(&test.dir(), SECRET));
    }

    #[test]
    fn what_happened_before_a_stretch_does_not_count_as_part_of_it() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let recording = store.start_recording(ready_session(&store)).unwrap();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let accepts = |live: &LiveRecording, ms| live.press(at(ms), WINDOW).is_some();

        let live = LiveRecording::new(recording, start);
        assert!(!accepts(&live, 5));
        live.check(SAFE, at(10));
        assert!(!accepts(&live, 5), "before the first check");
        assert!(!accepts(&live, 10));
        assert!(accepts(&live, 11));

        live.pause(at(100)).unwrap();
        assert!(!accepts(&live, 90));
        live.resume(at(200)).unwrap();
        for (ms, expected) in [(90, false), (150, false), (200, false), (201, true)] {
            assert_eq!(accepts(&live, ms), expected, "{ms}");
        }

        live.check(AWAY, at(300));
        assert!(!accepts(&live, 250));
        live.check(SAFE, at(400));
        assert!(!accepts(&live, 350));
        assert_eq!(live.press(at(450), WINDOW).unwrap().at_ms, 450);
    }

    #[test]
    fn only_the_recorded_part_is_marked_as_incomplete() {
        let test = Fixture::new();
        let mark = |from, until| {
            let cause = IncompleteCause::ObserverStopped;
            test.live
                .mark_incomplete(test.at(from), test.at(until), cause)
        };
        test.live.pause(test.at(100)).unwrap();
        // Noticed after the pause began, and entirely within it.
        assert!(mark(50, 150));
        assert!(!mark(110, 150));
        test.live.resume(test.at(200)).unwrap();
        assert!(mark(150, 250));
        test.live.stop(test.at(300)).unwrap();
        assert!(!mark(250, 300));
        test.live.save();
        let journal = test.open().journal;
        let marked: Vec<_> = journal
            .incomplete
            .iter()
            .map(|part| (part.start_ms, part.end_ms))
            .collect();
        assert_eq!(marked, [(50, 100), (200, 250)]);
    }

    #[test]
    fn a_mark_can_reach_back_over_a_pause_but_never_covers_it() {
        let test = Fixture::new();
        test.live.pause(test.at(100)).unwrap();
        test.live.resume(test.at(200)).unwrap();
        let cause = IncompleteCause::NotInTime;
        // Noticed only after recording went on: a moment before the pause, and one in it.
        assert!(test.live.mark_incomplete(test.at(90), test.at(90), cause));
        assert!(!test.live.mark_incomplete(test.at(150), test.at(150), cause));
        assert!(test.live.mark_incomplete(test.at(95), test.at(210), cause));
        test.live.stop(test.at(300)).unwrap();
        test.live.save();
        let journal = test.open().journal;
        let marked: Vec<_> = journal
            .incomplete
            .iter()
            .map(|part| (part.start_ms, part.end_ms))
            .collect();
        assert_eq!(marked, [(90, 100), (200, 210)]);
    }

    fn suspended(reason: SuspendReason) -> SessionState {
        SessionState::Paused(PauseReason::Suspended(reason))
    }

    /// Every way the surroundings can be unsafe, with the reason to give.
    fn risks() -> [(Surroundings, SuspendReason); 8] {
        let mut risks = [(SAFE, SuspendReason::PolicyUnavailable); 8];
        risks[0] = (AWAY, SuspendReason::OutsideScope);
        risks[1].0.active = WindowOwnership::Unknown;
        risks[1].1 = SuspendReason::UnknownWindow;
        risks[2].0.has_permissions = false;
        risks[2].1 = SuspendReason::PermissionLost;
        risks[3].0.window_exists = false;
        risks[3].1 = SuspendReason::WindowClosed;
        risks[4].0.focus = Focus::Secure;
        risks[4].1 = SuspendReason::SecureField;
        risks[5].0.secure_input = true;
        risks[5].1 = SuspendReason::SecureInput;
        risks[6].0.focus = Focus::Unknown;
        // Something worse than being away, while away.
        risks[7] = (
            Surroundings {
                secure_input: true,
                ..AWAY
            },
            SuspendReason::SecureInput,
        );
        risks
    }

    #[test]
    fn every_risk_suspends_and_leaves_only_a_gap_with_its_reason() {
        for (surroundings, reason) in risks() {
            let test = Fixture::new();
            let state = |ms| test.live.status(test.at(ms)).state;
            let before = test.live.interval().unwrap();
            assert!(test.live.check(surroundings, test.at(100)));
            assert_eq!(state(100), suspended(reason));
            assert_eq!(test.live.interval(), None);
            assert_eq!(test.offer(before, 90, SECRET), Err(Refused::NotRecording));
            // While it lasts, neither another check nor the user can resume.
            assert!(!test.live.check(surroundings, test.at(200)));
            assert_eq!(
                test.live.resume(test.at(200)),
                Err(ResumeRefused::Unsafe(reason))
            );
            assert_eq!(state(200), suspended(reason));

            let resumed = test.live.check(SAFE, test.at(300));
            assert_eq!(resumed, reason.resumes_by_itself(), "{reason:?}");
            if !resumed {
                assert_eq!(state(300), suspended(reason));
                assert_eq!(test.live.interval(), None);
                test.live.resume(test.at(300)).unwrap();
            }
            assert_eq!(state(300), SessionState::Recording);
            assert_eq!(test.offer(before, 90, SECRET), Err(Refused::NotRecording));
            assert!(test.live.interval().is_some());

            test.live.stop(test.at(400)).unwrap();
            test.live.save();
            let session = test.open();
            let gap = Gap {
                start_ms: 100,
                end_ms: Some(300),
                reason: PauseReason::Suspended(reason),
            };
            assert_eq!(session.journal.gaps(), [gap]);
            assert!(session.journal.events.is_empty());
            assert!(session.journal.assets.is_empty());
            assert!(!contains(&test.dir(), SECRET));
        }
    }

    #[test]
    fn a_manual_pause_outlasts_every_change_around_it() {
        for (surroundings, _) in risks() {
            let test = Fixture::new();
            test.live.pause(test.at(100)).unwrap();
            assert!(!test.live.check(surroundings, test.at(200)));
            assert!(!test.live.check(SAFE, test.at(300)));
            let state = test.live.status(test.at(300)).state;
            assert_eq!(state, SessionState::Paused(PauseReason::Manual));
        }
    }

    #[test]
    fn pausing_while_away_turns_off_the_automatic_resume() {
        let test = Fixture::new();
        test.live.check(AWAY, test.at(100));
        test.live.pause(test.at(200)).unwrap();
        assert!(!test.live.check(SAFE, test.at(300)));
        let state = test.live.status(test.at(300)).state;
        assert_eq!(state, SessionState::Paused(PauseReason::Manual));
        test.live.resume(test.at(400)).unwrap();
        assert!(test.live.interval().is_some());
    }

    /// Demonstral's own window counts as another window, so this is what pressing Resume
    /// there does.
    #[test]
    fn resuming_from_another_window_waits_for_the_user_to_return() {
        let test = Fixture::new();
        test.live.pause(test.at(100)).unwrap();
        test.live.check(AWAY, test.at(200));
        test.live.resume(test.at(200)).unwrap();
        let status = test.live.status(test.at(200));
        assert_eq!(status.state, suspended(SuspendReason::OutsideScope));
        assert_eq!(status.active_ms, 100);
        assert_eq!(test.live.interval(), None);
        assert!(test.live.check(SAFE, test.at(300)));
        assert!(test.live.interval().is_some());
    }

    #[test]
    fn something_worse_while_away_needs_an_explicit_resume() {
        let test = Fixture::new();
        test.live.check(AWAY, test.at(100));
        for (surroundings, reason) in risks() {
            if !reason.resumes_by_itself() {
                test.live.check(surroundings, test.at(200));
                break;
            }
        }
        assert!(!test.live.check(SAFE, test.at(300)));
        let status = test.live.status(test.at(300));
        assert_eq!(status.state, suspended(SuspendReason::PermissionLost));
        test.live.resume(test.at(300)).unwrap();
        test.live.save();
        // One gap directly after the other, each with its own reason.
        let journal = crate::Journal::read(&test.dir(), false).unwrap();
        let gaps: Vec<_> = journal
            .gaps()
            .iter()
            .map(|gap| (gap.start_ms, gap.end_ms))
            .collect();
        assert_eq!(gaps, [(100, Some(200)), (200, Some(300))]);
    }

    #[test]
    fn nothing_is_observed_before_the_first_check() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let recording = store.start_recording(ready_session(&store)).unwrap();
        let start = Instant::now();
        let live = LiveRecording::new(recording, start);
        assert_eq!(live.interval(), None);
        // It has a moment to finish.
        assert!(!live.expire(start + Duration::from_millis(CHECK_LASTS)));
        live.check(SAFE, start + Duration::from_millis(CHECK_LASTS));
        assert!(live.interval().is_some());
    }

    #[test]
    fn recording_suspends_when_the_checks_stop() {
        let unavailable = SuspendReason::PolicyUnavailable;
        for before in [SAFE, AWAY] {
            let test = Fixture::new();
            test.live.check(before, test.at(100));
            assert!(!test.live.expire(test.at(100 + CHECK_LASTS)));
            let late = test.at(101 + CHECK_LASTS);
            assert!(test.live.expire(late));
            assert_eq!(test.live.status(late).state, suspended(unavailable));
            assert_eq!(test.live.interval(), None);
            let refused = Err(ResumeRefused::Unsafe(unavailable));
            assert_eq!(test.live.resume(late), refused);
            // The checks are back, but only the user resumes.
            assert!(!test.live.check(SAFE, late));
            test.live.resume(late).unwrap();
            assert!(test.live.interval().is_some());
        }
    }

    /// A shot of the window that shows one colour.
    fn shot(shows: u8) -> Shot {
        Shot {
            scope: WINDOW,
            width: 4,
            height: 2,
            mapping: Mapping {
                origin: ScreenPoint { x: -200.0, y: 40.0 },
                scale: 2.0,
            },
            pixels: [shows, 0, 0, 255].repeat(8),
        }
    }

    impl Fixture {
        /// Takes a screenshot between these times.
        fn sample(&self, from: u64, until: u64, shows: u8) {
            self.live.check(SAFE, self.at(from));
            let sample = self.live.start_sample(self.at(from)).unwrap();
            self.live
                .finish_sample(sample, Ok(shot(shows)), self.at(until));
        }

        fn click(&self, at: u64) -> Result<(), Refused> {
            let press = self.live.press(self.at(at), WINDOW).unwrap();
            self.release(press, at + 50)
        }

        fn release(&self, press: Press, at: u64) -> Result<(), Refused> {
            let window = WindowContext {
                app: "Fixture".into(),
                title: None,
            };
            let target = Target::Fallback {
                at: Point { x: 1.0, y: 1.0 },
                secure_field_check: SecureFieldCheck::Unavailable,
            };
            self.live.offer_click(press, self.at(at), window, target)
        }

        /// The colours of all saved images, by asset.
        fn saved(&self) -> Vec<u8> {
            let mut files: Vec<_> = fs::read_dir(self.dir().join("assets"))
                .unwrap()
                .map(|file| file.unwrap().path())
                .collect();
            files.sort();
            let first_pixel = |path| {
                let file = std::io::BufReader::new(fs::File::open(path).unwrap());
                let mut reader = png::Decoder::new(file).read_info().unwrap();
                let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
                reader.next_frame(&mut pixels).unwrap();
                pixels[0]
            };
            files.into_iter().map(first_pixel).collect()
        }

        /// Stops at `at`, and returns the images of every click.
        fn images(&self, at: u64) -> Vec<(Image, Image)> {
            self.live.stop(self.at(at)).unwrap();
            self.live.save();
            let events = self.open().journal.events.into_iter();
            events
                .map(|event| match event.action {
                    Action::Click(click) => (click.before, click.after),
                    other => panic!("{other:?}"),
                })
                .collect()
        }
    }

    #[test]
    fn a_click_is_saved_with_its_images_and_nothing_else_is() {
        let test = Fixture::new();
        for (at, shows) in [(100, 1), (600, 2), (1100, 3)] {
            test.sample(at, at + 50, shows);
        }
        test.click(1200).unwrap();
        test.sample(1600, 1650, 4);
        assert!(!test.live.settle(test.at(1700)));
        test.sample(2100, 2150, 4);
        test.live.save();
        assert_eq!(test.live.status(test.at(2200)).steps, 0);
        assert!(test.saved().is_empty());
        assert!(test.live.settle(test.at(2500)));
        test.live.save();
        assert_eq!(test.live.status(test.at(2500)).steps, 1);
        // Twenty seconds in which nothing is done.
        for at in (2600..22_600).step_by(500) {
            test.sample(at, at + 50, (at / 100) as u8);
            assert!(!test.live.settle(test.at(at + 60)));
        }
        let images = test.images(22_700);
        assert_eq!(test.saved(), [3, 4]);
        let expected = |asset, from, until| {
            Image::Captured(Screenshot {
                asset: AssetId(asset),
                scope: WINDOW,
                taken_from_ms: from,
                taken_until_ms: until,
                width: 4,
                height: 2,
                mapping: shot(0).mapping,
            })
        };
        let after = expected(2, 2100, 2150);
        assert_eq!(images, [(expected(1, 1100, 1150), after)]);
        let session = test.open();
        assert_eq!(session.journal.events[0].evidence, [AssetId(1), AssetId(2)]);
        assert!(session.missing_assets.is_empty());
    }

    #[test]
    fn clicks_that_change_nothing_share_one_image() {
        let test = Fixture::new();
        let mut at = 100;
        for _ in 0..3 {
            for from in [at, at + 500, at + 1000] {
                test.sample(from, from + 50, 7);
            }
            test.click(at + 1100).unwrap();
            test.live.save();
            at += 1200;
        }
        let images = test.images(at);
        assert_eq!(images.len(), 3);
        assert_eq!(test.saved(), [7]);
        for (before, after) in images {
            assert_eq!(before.screenshot().unwrap().asset, AssetId(1));
            if let Some(after) = after.screenshot() {
                assert_eq!(after.asset, AssetId(1));
            }
        }
    }

    type BreakOff<'a> = &'a dyn Fn(&LiveRecording, Instant);

    /// 200 stands for a secret that is on screen while recording is paused, suspended or
    /// stopped.
    #[test]
    fn breaking_off_drops_every_frame_and_everything_under_way() {
        let secure = Surroundings {
            focus: Focus::Secure,
            ..SAFE
        };
        let breaks: [(BreakOff, NoImage); 3] = [
            (&|live, now| live.pause(now).unwrap(), NoImage::Paused),
            (
                &|live, now| assert!(live.check(secure, now)),
                NoImage::Paused,
            ),
            (&|live, now| live.stop(now).unwrap(), NoImage::Stopped),
        ];
        for (break_off, reason) in breaks {
            let test = Fixture::new();
            test.sample(100, 150, 1);
            test.click(500).unwrap();
            test.sample(600, 650, 2);
            test.live.check(SAFE, test.at(1100));
            let under_way = test.live.start_sample(test.at(1100)).unwrap();
            break_off(&test.live, test.at(1150));
            assert!(test.live.start_sample(test.at(1200)).is_none());
            test.live
                .finish_sample(under_way, Ok(shot(200)), test.at(1200));

            if reason == NoImage::Paused {
                // Also if it arrives only after recording went on.
                test.live.check(SAFE, test.at(2000));
                test.live.resume(test.at(2000)).unwrap();
                let press = test.live.press(test.at(2050), WINDOW).unwrap();
                test.live.pause(test.at(2060)).unwrap();
                test.live.resume(test.at(2070)).unwrap();
                assert_eq!(test.release(press, 2080), Err(Refused::NotRecording));
                test.click(2100).unwrap();
                test.live.stop(test.at(2200)).unwrap();
            }
            test.live.save();
            let events = test.open().journal.events;
            let Action::Click(first) = &events[0].action else {
                panic!("{events:?}");
            };
            assert!(matches!(first.before, Image::Captured(_)));
            assert_eq!(first.after, Image::Unavailable(reason));
            if let Some(second) = events.get(1) {
                // Nothing from before the break counts any more.
                let Action::Click(second) = &second.action else {
                    panic!("{events:?}");
                };
                assert_eq!(second.before, Image::Unavailable(NoImage::NotInTime));
                assert_eq!(second.after, Image::Unavailable(NoImage::Stopped));
            }
            assert_eq!(test.saved(), [1]);
        }
    }

    #[test]
    fn a_click_without_room_to_save_it_is_marked_and_keeps_its_place() {
        let test = Fixture::new();
        let during = test.live.interval().unwrap();
        test.click(10).unwrap();
        for at in 0..QUEUE as u64 - 1 {
            test.offer(during, 100 + at, "queued").unwrap();
        }
        assert_eq!(test.click(500), Err(Refused::QueueFull));
        test.live.stop(test.at(600)).unwrap();
        test.live.save();
        let journal = test.open().journal;
        assert_eq!(journal.events.len(), QUEUE);
        assert!(matches!(journal.events[0].action, Action::Click(_)));
        assert_eq!(journal.incomplete[0].start_ms, 500);
    }

    impl Fixture {
        fn mark(&self, at: u64, label: &str) -> Result<(), Refused> {
            let window = WindowContext {
                app: "Fixture".into(),
                title: Some("Fixture Controls".into()),
            };
            self.live
                .checkpoint(self.at(at), WINDOW, HumanLabel::new(label), window)
        }

        /// Every event as its time and what it is.
        fn events(&self) -> Vec<(u64, String)> {
            let events = self.open().journal.events.into_iter();
            events
                .map(|event| (event.at_ms, event.action.instruction()))
                .collect()
        }
    }

    const CLICK: &str = "Click a control that could not be identified";

    #[test]
    fn a_checkpoint_is_saved_with_its_label_window_and_image() {
        let test = Fixture::new();
        test.sample(100, 150, 5);
        test.mark(400, " Price shown ").unwrap();
        assert!(!test.live.settle(test.at(500)), "a click may be on its way");
        assert!(test.live.settle(test.at(700)));
        test.live.save();
        assert_eq!(test.live.status(test.at(700)).steps, 1);
        test.live.stop(test.at(2000)).unwrap();
        test.live.save();
        let session = test.open();
        let [event] = &session.journal.events[..] else {
            panic!("{:?}", session.journal.events);
        };
        let Action::Checkpoint(checkpoint) = &event.action else {
            panic!("{event:?}");
        };
        assert_eq!(event.at_ms, 400);
        assert_eq!(event.evidence, [AssetId(1)]);
        assert_eq!(checkpoint.label, HumanLabel::new("Price shown"));
        assert_eq!(checkpoint.window.title.as_deref(), Some("Fixture Controls"));
        assert!(matches!(&checkpoint.image, Image::Captured(image) if image.taken_until_ms == 150));
        assert_eq!(test.saved(), [5]);
        let step = &session.workflow.steps()[0];
        assert_eq!(step.instruction, "Price shown");
        assert_eq!(step.source_events, [event.id]);
    }

    #[test]
    fn checkpoints_and_clicks_are_saved_in_the_order_in_which_they_were_made() {
        let test = Fixture::new();
        test.click(100).unwrap();
        test.mark(300, "one").unwrap();
        // Looked up only after the checkpoint, although it was made before.
        test.click(200).unwrap();
        test.click(400).unwrap();
        test.mark(500, "two").unwrap();
        test.mark(501, "three").unwrap();
        test.live.stop(test.at(600)).unwrap();
        test.live.save();
        let expected = [
            (100, CLICK),
            (200, CLICK),
            (300, "one"),
            (400, CLICK),
            (500, "two"),
            (501, "three"),
        ];
        assert_eq!(
            test.events(),
            expected.map(|(at, what)| (at, what.to_string()))
        );
    }

    #[test]
    fn a_checkpoint_is_refused_unless_recording_is_going_on_and_safe() {
        let test = Fixture::new();
        test.mark(50, "kept").unwrap();
        test.live.pause(test.at(100)).unwrap();
        assert_eq!(test.mark(150, SECRET), Err(Refused::NotRecording));
        test.live.resume(test.at(200)).unwrap();
        test.live.check(AWAY, test.at(300));
        assert_eq!(test.mark(350, SECRET), Err(Refused::NotRecording));
        test.live.check(SAFE, test.at(400));
        // The checks have stopped, but nobody has noticed yet.
        let late = 401 + CHECK_LASTS;
        assert_eq!(test.mark(late, SECRET), Err(Refused::NotRecording));
        test.live.stop(test.at(late)).unwrap();
        assert_eq!(test.mark(late, SECRET), Err(Refused::NotRecording));
        test.live.save();
        assert_eq!(test.events(), [(50, "kept".to_string())]);
        assert!(!contains(&test.dir(), SECRET));
    }

    #[test]
    fn a_checkpoint_without_room_is_marked_as_incomplete() {
        let test = Fixture::new();
        for at in 0..QUEUE as u64 {
            test.mark(100 + at, "queued").unwrap();
        }
        assert_eq!(test.mark(500, SECRET), Err(Refused::QueueFull));
        test.live.stop(test.at(600)).unwrap();
        test.live.save();
        let journal = test.open().journal;
        assert_eq!(journal.events.len(), QUEUE);
        assert_eq!(journal.incomplete[0].start_ms, 500);
        assert!(!contains(&test.dir(), SECRET));
    }
}
