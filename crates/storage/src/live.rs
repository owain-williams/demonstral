//! A recording in progress, as the recorder panel and capture use it.

use std::{
    collections::VecDeque,
    fmt,
    sync::{Mutex, MutexGuard},
    time::Instant,
};

use demonstral_engine::{
    Action, Chosen, Click, FinishedClick, Frame, Frames, Gate, Image, Incomplete, IncompleteCause,
    Interruption, Interval, InvalidTransition, NoImage, NotRecording, PauseReason, REPORTED,
    SelectedWindow, SessionAction, SessionState, Shot, SuspendReason, Target, WindowContext,
};
use demonstral_model::AssetId;
use demonstral_policy::Surroundings;

use crate::{Error, Recording};

/// Observations that may wait to be saved. Beyond this, more are refused.
const QUEUE: usize = 64;

/// How old the last check of the surroundings may be, in milliseconds. Beyond this it is
/// unknown whether recording is safe.
const CHECK_LASTS: u64 = 1000;

/// How long macOS may take to activate a window that was pressed, in milliseconds. Until then
/// a check can still find the window before it.
const ACTIVATES: u64 = 500;

/// How long a button that is held down puts off saving a change of window, in milliseconds.
const HELD: u64 = 2000;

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
    window: u32,
}

impl Sample {
    /// The window to take it of.
    pub fn window(&self) -> u32 {
        self.window
    }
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
    /// The selected window that is active, or was last. `None` until one has been.
    pub window: Option<WindowContext>,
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
/// drops them in the same call. A click is saved once its image from afterwards is known, for
/// which `settle` has to be called several times a second.
///
/// After each check that finds a selected window active, `moved_to` has to be told which.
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
    place: Place,
    queue: VecDeque<Entry>,
    steps: usize,
    problem: Option<String>,
}

/// Which selected window the user is in.
#[derive(Default)]
struct Place {
    /// As far as that is saved, or about to be.
    window: Option<SelectedWindow>,
    /// Later changes, which are put off until it is certain that no click came before them.
    moves: VecDeque<(u64, SelectedWindow)>,
    /// When `window` was pressed, if no check has found it active since.
    pressed_ms: Option<u64>,
}

impl Place {
    fn latest(&self) -> Option<&SelectedWindow> {
        let last = self.moves.back().map(|(_, window)| window);
        last.or(self.window.as_ref())
    }
}

enum Entry {
    /// Made by the user or by a check, so there are few of these.
    Change(SessionAction, u64),
    Action(u64, Action),
    Click(Box<FinishedClick>),
    ScopeChange(u64, WindowContext),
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
                place: Place::default(),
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
            window: live.place.latest().map(|window| window.context.clone()),
            risk: live.risk_at(now),
            problem: live.problem.clone(),
        }
    }

    /// The current stretch of recording. `None` when nothing may be observed.
    pub fn interval(&self) -> Option<Interval> {
        let live = self.live();
        live.gate.interval().filter(|_| live.risk.is_none())
    }

    /// The button was pressed in a selected window, or perhaps elsewhere. Keeps the images from
    /// before that. `None` if `at` was before the current stretch of recording, even
    /// if it is only noticed now, or if nothing may be observed.
    pub fn press(&self, at: Instant) -> Option<Press> {
        let at_ms = self.ms(at);
        let mut live = self.live();
        let during = live.gate.interval().filter(|_| live.risk.is_none())?;
        let began = live.open_stretch()?;
        // In the same millisecond, the order is unknown.
        if at_ms <= began {
            return None;
        }
        live.frames.press(at_ms);
        Some(Press { during, at_ms })
    }

    /// The last press was not in a selected window, or did not become a click.
    pub fn forget_press(&self) {
        self.live().frames.forget_press();
    }

    /// The press was in this window, which it activates if another one was active. What was
    /// shown before is no longer the result of the click before, also if this becomes a drag.
    /// Returns whether there is something to save.
    pub fn pressed_in(&self, press: Press, window: &SelectedWindow) -> bool {
        let mut live = self.live();
        if live.gate.admit(press.during).is_err() {
            return false;
        }
        let moved = live.save_moves(press.at_ms.saturating_sub(1));
        let finished = live.frames.next_interaction(press.at_ms);
        let is_finished = live.queue_click(finished);
        live.frames.pressed_in(window.scope());
        let is_new = live.place.window.as_ref().map(|now| now.id) != Some(window.id);
        if !is_new {
            return moved || is_finished;
        }
        // A check may have found the window active before it was known why.
        let is_noticed = live
            .place
            .moves
            .pop_front_if(|(_, to)| to.id == window.id)
            .is_some();
        live.enter(press.at_ms, window.clone());
        live.place.pressed_ms = (!is_noticed).then_some(press.at_ms);
        true
    }

    /// A check found this selected window active. If it is another one than before, that is
    /// an event, which `settle` passes on for saving once its place in the order is certain.
    pub fn moved_to(&self, window: SelectedWindow, now: Instant) {
        let at_ms = self.ms(now);
        let mut live = self.live();
        if live.gate.interval().is_none() || live.risk.is_some() {
            return;
        }
        let place = &mut live.place;
        match place.latest() {
            Some(latest) if latest.id == window.id => {
                if place.moves.is_empty() {
                    place.pressed_ms = None;
                    // Its title may have changed.
                    place.window = Some(window);
                }
            }
            Some(_) => {
                let is_activating = place
                    .pressed_ms
                    .is_some_and(|pressed_ms| at_ms < pressed_ms + ACTIVATES);
                if !is_activating {
                    place.pressed_ms = None;
                    place.moves.push_back((at_ms, window));
                }
            }
            // Where a recording begins is not a change.
            None => place.window = Some(window),
        }
    }

    /// The user added a window. Accept this before anything in it is looked at. Returns false,
    /// and then the window must not be added, if the recording has ended.
    pub fn extend_scope(&self, added: WindowContext, now: Instant) -> bool {
        let at_ms = self.ms(now);
        let mut live = self.live();
        let can_save = matches!(
            live.gate.state(),
            SessionState::Recording | SessionState::Paused(_)
        );
        if can_save {
            live.save_moves(at_ms);
            let finished = live.frames.next_interaction(at_ms);
            live.queue_click(finished);
            live.queue.push_back(Entry::ScopeChange(at_ms, added));
        }
        can_save
    }

    /// Asks to take a screenshot of the active window, which starts now. `None` if nothing may
    /// be captured, if no selected window has been active yet, or if too many images are waiting to be saved.
    pub fn start_sample(&self, now: Instant) -> Option<Sample> {
        let from_ms = self.ms(now);
        let mut live = self.live();
        let during = live
            .gate
            .interval()
            .filter(|_| live.risk_at(from_ms).is_none())?;
        let window = live.place.latest()?.id;
        live.frames.make_room().then_some(Sample {
            during,
            from_ms,
            window,
        })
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
    /// and passes on changes of window.
    /// Call this only if every press so far has been passed on. Returns whether there is
    /// something to save.
    pub fn settle(&self, now: Instant) -> bool {
        let now_ms = self.ms(now);
        let mut live = self.live();
        // A click that is not known yet would have to come first.
        let is_held = live
            .frames
            .pressed_at()
            .is_some_and(|pressed_ms| now_ms < pressed_ms + HELD);
        let moved = !is_held && live.save_moves(now_ms.saturating_sub(REPORTED));
        let finished = live.frames.settle(now_ms);
        live.queue_click(finished) || moved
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
        window: SelectedWindow,
        target: Target,
    ) -> Result<(), Refused> {
        let released_ms = self.ms(released);
        let mut live = self.live();
        if let Err(refused) = live.admit(press.during, press.at_ms) {
            live.frames.forget_press();
            return Err(refused);
        }
        let scope = window.scope();
        let finished = live
            .frames
            .click(press.at_ms, released_ms, scope, window.context, target);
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
            let is_step = match &entry {
                Entry::Action(_, action) => action.is_step(),
                Entry::Click(_) => true,
                _ => false,
            };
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
                    live.frames.end(NoImage::Stopped);
                    live.place.moves.clear();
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
        self.gate.state().after(action)?;
        // While they can still be saved.
        self.save_moves(u64::MAX);
        self.place.pressed_ms = None;
        let at_ms = self.gate.apply(action, at_ms)?;
        if self.gate.interval().is_none() {
            if let Some((_, ended)) = self.stretches.last_mut() {
                ended.get_or_insert(at_ms);
            }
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

    /// Whether something observed in `during` can still be accepted. Finishes the click before
    /// it, so that everything is saved in order.
    fn admit(&mut self, during: Interval, at_ms: u64) -> Result<(), Refused> {
        self.gate
            .admit(during)
            .map_err(|NotRecording| Refused::NotRecording)?;
        let finished = self.frames.next_interaction(at_ms);
        self.queue_click(finished);
        if self.queue.len() >= QUEUE {
            self.mark_incomplete(at_ms, at_ms, IncompleteCause::QueueFull);
            return Err(Refused::QueueFull);
        }
        Ok(())
    }

    /// Passes on the changes of window up to `until_ms`. Returns whether there were any.
    fn save_moves(&mut self, until_ms: u64) -> bool {
        let mut moved = false;
        while let Some((at_ms, window)) = self
            .place
            .moves
            .pop_front_if(|(at_ms, _)| *at_ms <= until_ms)
        {
            self.enter(at_ms, window);
            moved = true;
        }
        moved
    }

    /// The user went to this window at `at_ms`. That ends the wait for the result of a click in
    /// the window before. Only where a recording begins is it not an event.
    fn enter(&mut self, at_ms: u64, window: SelectedWindow) {
        let finished = self.frames.next_interaction(at_ms);
        self.queue_click(finished);
        let context = window.context.clone();
        if self.place.window.replace(window).is_none() {
            return;
        }
        if self.queue.len() >= QUEUE {
            self.mark_incomplete(at_ms, at_ms, IncompleteCause::QueueFull);
        } else {
            let change = Action::WindowChange { window: context };
            self.queue.push_back(Entry::Action(at_ms, change));
        }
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
        Entry::ScopeChange(at_ms, added) => recording.extend_scope(at_ms, added).map(drop),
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
        Change, Event, Gap, Lifecycle, Mapping, Point, Scope, ScreenPoint, Screenshot,
        SecureFieldCheck,
    };
    use demonstral_policy::{Focus, WindowOwnership};

    use super::*;
    use crate::{Session, SessionId, SessionStore, tests::ready_session};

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
            live.moved_to(window(1), start);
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
                action: Action::Checkpoint {
                    label: Some(text.into()),
                },
            })
        }

        fn open(&self) -> Session {
            self.store.open(self.id).unwrap()
        }
    }

    fn window(id: u32) -> SelectedWindow {
        SelectedWindow {
            id,
            context: WindowContext {
                app: "Fixture".into(),
                title: Some(format!("Window {id}")),
            },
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
                window: Some(window(1).context),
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
        let accepts = |live: &LiveRecording, ms| live.press(at(ms)).is_some();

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
        assert_eq!(live.press(at(450)).unwrap().at_ms, 450);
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

    fn target() -> Target {
        Target::Fallback {
            at: Point { x: 1.0, y: 1.0 },
            secure_field_check: SecureFieldCheck::Unavailable,
        }
    }

    /// A shot of the window that shows one colour.
    fn shot(shows: u8) -> Shot {
        shot_of(WINDOW, shows)
    }

    fn shot_of(scope: Scope, shows: u8) -> Shot {
        Shot {
            scope,
            width: 4,
            height: 2,
            mapping: Mapping {
                origin: ScreenPoint { x: -200.0, y: 40.0 },
                scale: 2.0,
            },
            window: ScreenPoint { x: -200.0, y: 40.0 },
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
            let press = self.live.press(self.at(at)).unwrap();
            self.live.pressed_in(press, &window(1));
            self.release(press, at + 50)
        }

        fn release(&self, press: Press, at: u64) -> Result<(), Refused> {
            let target = target();
            self.live.offer_click(press, self.at(at), window(1), target)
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
                window: Some(shot(0).window),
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
                let press = test.live.press(test.at(2050)).unwrap();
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
        /// What a check that finds this window active leads to.
        fn active(&self, id: u32, at: u64) {
            self.live.check(SAFE, self.at(at));
            self.live.moved_to(window(id), self.at(at));
        }

        fn click_in(&self, id: u32, at: u64) {
            let press = self.live.press(self.at(at)).unwrap();
            self.live.pressed_in(press, &window(id));
            let released = self.at(at + 50);
            self.live
                .offer_click(press, released, window(id), target())
                .unwrap();
        }

        /// Stops at `at`, and returns every event as its time and what it is about.
        fn told(&self, at: u64) -> Vec<(u64, String)> {
            self.live.stop(self.at(at)).unwrap();
            self.live.save();
            let title = |context: &WindowContext| context.title.clone().unwrap();
            let tell = |event: &Event| {
                let what = match &event.action {
                    Action::Click(click) => format!("click {}", title(&click.window)),
                    Action::WindowChange { window } => format!("change {}", title(window)),
                    Action::ScopeChange { added } => format!("added {}", title(added)),
                    Action::Checkpoint { .. } => "checkpoint".into(),
                };
                (event.at_ms, what)
            };
            self.open().journal.events.iter().map(tell).collect()
        }
    }

    fn told(events: &[(u64, &str)]) -> Vec<(u64, String)> {
        let events = events.iter();
        events.map(|(at, what)| (*at, (*what).into())).collect()
    }

    #[test]
    fn each_change_of_window_is_one_event_and_recording_goes_on() {
        let test = Fixture::new();
        for (id, at) in [(1, 100), (2, 200), (2, 300), (2, 400), (1, 900), (1, 1000)] {
            test.active(id, at);
            let status = test.live.status(test.at(at));
            assert_eq!(status.window, Some(window(id).context), "at once");
            assert_eq!(status.state, SessionState::Recording);
        }
        // It waits a moment, in case a click came first.
        assert!(!test.live.settle(test.at(200 + REPORTED - 1)));
        assert!(test.live.settle(test.at(200 + REPORTED)));
        let expected = told(&[(200, "change Window 2"), (900, "change Window 1")]);
        assert_eq!(test.told(1100), expected);
        assert!(test.open().journal.gaps().is_empty());
        assert_eq!(test.open().workflow.steps().len(), 2);
    }

    #[test]
    fn a_click_that_changes_the_window_comes_after_that_one_change() {
        for is_noticed_first in [false, true] {
            let test = Fixture::new();
            test.active(1, 100);
            let press = test.live.press(test.at(200)).unwrap();
            if is_noticed_first {
                // While the click is still being looked up.
                test.active(2, 230);
            }
            assert!(test.live.pressed_in(press, &window(2)));
            if !is_noticed_first {
                // This check still found the window before.
                test.active(1, 260);
            }
            test.active(2, 330);
            assert!(!test.live.settle(test.at(300)));
            let released = test.at(700);
            test.live
                .offer_click(press, released, window(2), target())
                .unwrap();
            let expected = told(&[(200, "change Window 2"), (200, "click Window 2")]);
            assert_eq!(test.told(1000), expected, "{is_noticed_first}");
        }
    }

    #[test]
    fn a_click_whose_result_is_another_window_comes_before_the_change() {
        let test = Fixture::new();
        let press = test.live.press(test.at(200)).unwrap();
        test.live.pressed_in(press, &window(1));
        // The window opens before the click has been released.
        test.active(2, 230);
        assert!(!test.live.settle(test.at(600)));
        test.live
            .offer_click(press, test.at(610), window(1), target())
            .unwrap();
        assert!(test.live.settle(test.at(620)));
        let expected = told(&[(200, "click Window 1"), (230, "change Window 2")]);
        assert_eq!(test.told(1000), expected);
    }

    #[test]
    fn a_press_that_does_not_activate_its_window_is_corrected() {
        let test = Fixture::new();
        test.click_in(2, 200);
        test.active(1, 200 + ACTIVATES - 1);
        test.active(1, 200 + ACTIVATES);
        let expected = told(&[
            (200, "change Window 2"),
            (200, "click Window 2"),
            (200 + ACTIVATES, "change Window 1"),
        ]);
        assert_eq!(test.told(1000), expected);
    }

    #[test]
    fn returning_to_another_selected_window_is_a_change_after_the_gap() {
        let test = Fixture::new();
        test.live.check(AWAY, test.at(100));
        // Not while suspended.
        test.live.moved_to(window(2), test.at(150));
        assert_eq!(
            test.live.status(test.at(150)).window,
            Some(window(1).context)
        );
        test.active(2, 200);
        assert!(test.live.interval().is_some());
        assert_eq!(test.told(300), told(&[(200, "change Window 2")]));
        assert_eq!(test.open().journal.gaps().len(), 1);
    }

    #[test]
    fn an_image_from_before_is_never_of_the_window_before() {
        let test = Fixture::new();
        test.sample(100, 150, 1);
        // Clicked at once, and only after its own image was taken.
        test.click_in(2, 200);
        test.active(2, 300);
        let sample = test.live.start_sample(test.at(400)).unwrap();
        assert_eq!(sample.window(), 2);
        let shot = shot_of(Scope::Window(2), 2);
        test.live.finish_sample(sample, Ok(shot), test.at(450));
        test.click_in(2, 500);
        test.live.stop(test.at(600)).unwrap();
        test.live.save();
        let events = test.open().journal.events;
        let before = |event: &Event| match &event.action {
            Action::Click(click) => Some(click.before),
            _ => None,
        };
        let before: Vec<_> = events.iter().filter_map(before).collect();
        assert_eq!(before[0], Image::Unavailable(NoImage::NotInTime));
        assert_eq!(before[1].screenshot().unwrap().scope, Scope::Window(2));
        assert_eq!(test.saved(), [2]);
    }

    #[test]
    fn adding_a_window_is_an_event_in_the_gap_and_not_a_step() {
        let test = Fixture::new();
        test.live.check(AWAY, test.at(100));
        assert!(test.live.extend_scope(window(2).context, test.at(150)));
        test.live.save();
        assert_eq!(test.live.status(test.at(150)).steps, 0);
        assert_eq!(test.live.interval(), None, "it is not active yet");
        test.active(2, 200);
        let expected = told(&[(150, "added Window 2"), (200, "change Window 2")]);
        assert_eq!(test.told(300), expected);
        let session = test.open();
        assert_eq!(session.workflow.steps().len(), 1);
        assert_eq!(session.journal.gaps()[0].end_ms, Some(200));
        assert!(!test.live.extend_scope(window(3).context, test.at(400)));
    }

    #[test]
    fn a_change_of_window_without_room_to_save_it_is_marked() {
        let test = Fixture::new();
        let during = test.live.interval().unwrap();
        for _ in 0..QUEUE {
            test.offer(during, 1, "queued").unwrap();
        }
        test.active(2, 100);
        assert_eq!(test.told(400).len(), QUEUE);
        let missed = Incomplete {
            start_ms: 100,
            end_ms: 100,
            cause: IncompleteCause::QueueFull,
        };
        assert_eq!(test.open().journal.incomplete, [missed]);
    }
}
