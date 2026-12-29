//! A recording in progress, as the recorder panel and capture use it.

use std::{
    collections::VecDeque,
    fmt,
    sync::{Mutex, MutexGuard},
    time::Instant,
};

use demonstral_engine::{
    Action, Checkpoint, Chosen, Extent, Finished, FocusedControl, Frame, Frames, Gate, Held, Image,
    Incomplete, IncompleteCause, Interaction, Interruption, Interval, InvalidTransition, NoImage,
    NotRecording, PauseReason, Point, Scope, SessionAction, SessionState, Shot, SuspendReason,
    Target, WindowContext, WindowUsed,
};
use demonstral_model::AssetId;
use demonstral_policy::Surroundings;

use crate::{Error, Recording};

/// Observations that may wait to be saved. Beyond this, more are refused.
const QUEUE: usize = 64;

/// How old the last check of the surroundings may be, in milliseconds. Beyond this it is
/// unknown whether recording is safe.
const CHECK_LASTS: u64 = 1000;

/// How long looks at the focus may fail before that is marked, and how often the mark is then
/// extended, in milliseconds.
const FOCUS_PATIENCE: u64 = 1000;

/// An interaction without images, on the way to being saved.
#[derive(Debug)]
pub struct Observation {
    /// Taken from `LiveRecording::interval` before looking at anything.
    pub during: Interval,
    /// Time since the recording started.
    pub at_ms: u64,
    pub action: Action,
}

/// A press of a button, or the start of a scroll, while recording. What it becomes is not known yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    during: Interval,
    at_ms: u64,
}

/// The keyboard focus came to a control.
#[derive(Debug)]
pub struct FocusChange {
    /// Taken from `LiveRecording::interval` before looking at anything.
    pub during: Interval,
    /// When the focus was last known to be elsewhere.
    pub from: Instant,
    /// When it was seen to be at this control.
    pub at: Instant,
    pub control: FocusedControl,
    pub is_text_entry: bool,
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
    /// The selected window that was used last. `None` until one was seen in use.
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
/// Screenshots are kept in memory until an interaction needs them. Pausing, suspending or stopping
/// drops them in the same call. An interaction is saved once its image from afterwards is known,
/// for which `settle` has to be called several times a second. That also lets go of checkpoints.
///
/// A click or drag is reported with `press`, `hold`, `drag_to` and `release`, and a scroll with
/// `press_to_scroll`, `scroll` and `scroll_on`. If recording breaks off during a scroll or drag,
/// what is known of it is kept and marked as cut short; for a press that could still have become
/// anything, that moment is marked as incomplete.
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
    /// The window that was used last, and when it was last found to be another one than before.
    used: Option<(WindowContext, u64)>,
    /// Changes of focus and window, and checkpoints, that wait until the click or press before them
    /// is finished. In the order in which they happened.
    later: VecDeque<Later>,
    /// Set while looks at the focus fail.
    focus_failing: Option<FocusFailing>,
    steps: usize,
    problem: Option<String>,
}

struct FocusFailing {
    /// What is not marked yet starts here.
    from_ms: u64,
    is_marked: bool,
}

struct Later {
    at_ms: u64,
    entry: Entry,
    /// False while a press from before it may still have to be passed on.
    is_due: bool,
}

enum Entry {
    /// Made by the user or by a check, so there are few of these.
    Change(SessionAction, u64),
    Action(u64, Action),
    Pointer(Box<Finished>),
    Checkpoint {
        at_ms: u64,
        label: Option<String>,
        window: WindowContext,
        image: Chosen,
    },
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
                used: None,
                later: VecDeque::new(),
                focus_failing: None,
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
            window: live.used.as_ref().map(|(window, _)| window.clone()),
            risk: live.risk_at(now),
            problem: live.problem.clone(),
        }
    }

    /// The current stretch of recording. `None` when nothing may be observed.
    pub fn interval(&self) -> Option<Interval> {
        let live = self.live();
        live.gate.interval().filter(|_| live.risk.is_none())
    }

    /// A button was pressed, perhaps outside the selected windows. Keeps the images from before
    /// that. `None` if `at` was before the current stretch of recording, even
    /// if it is only noticed now, or if nothing may be observed.
    pub fn press(&self, at: Instant) -> Option<Press> {
        self.begin(at, Frames::press)
    }

    /// The same for the start of a scroll.
    pub fn press_to_scroll(&self, at: Instant) -> Option<Press> {
        self.begin(at, Frames::press_to_scroll)
    }

    fn begin(&self, at: Instant, begin: impl FnOnce(&mut Frames, u64)) -> Option<Press> {
        let at_ms = self.ms(at);
        let mut live = self.live();
        let during = live.gate.interval().filter(|_| live.risk.is_none())?;
        let began = live.open_stretch()?;
        // In the same millisecond, the order is unknown.
        if at_ms <= began {
            return None;
        }
        // They are passed on in order, so there is none left from before this one.
        live.none_before(at_ms);
        begin(&mut live.frames, at_ms);
        Some(Press { during, at_ms })
    }

    /// The last press or scroll was not in a selected window, or may not be recorded. Returns
    /// whether there is something to save.
    pub fn forget_press(&self) -> bool {
        let mut live = self.live();
        live.frames.forget_press();
        live.queue_later()
    }

    /// The press or scroll was in this selected window, which was in use by `now`. Accepts a
    /// change of window right before it if another one was used before, or drops it like `offer`
    /// does. Call this before `hold` or `scroll`. Returns whether there is something to save.
    pub fn enter_by_press(
        &self,
        press: Press,
        window: &WindowContext,
        now: Instant,
    ) -> Result<bool, Refused> {
        let now_ms = self.ms(now);
        let mut live = self.live();
        live.gate
            .admit(press.during)
            .map_err(|NotRecording| Refused::NotRecording)?;
        if !live.is_other(window) {
            live.use_window(window, now_ms);
            return Ok(false);
        }
        live.admit(press.during, press.at_ms)?;
        live.use_window(window, now_ms);
        live.queue
            .push_back(Entry::Action(press.at_ms, change_to(window)));
        Ok(true)
    }

    /// A check that began at `from` found this selected window in use by `now`. Accepts a change
    /// of window if another one was used before, or drops it like `offer` does. That ends the
    /// wait for the image from after a click before it. Call this only if every press so far has
    /// been passed on. Returns whether there is something to save.
    pub fn enter(
        &self,
        during: Interval,
        window: &WindowContext,
        from: Instant,
        now: Instant,
    ) -> Result<bool, Refused> {
        let (from_ms, now_ms) = (self.ms(from), self.ms(now));
        let mut live = self.live();
        live.gate
            .admit(during)
            .map_err(|NotRecording| Refused::NotRecording)?;
        live.enter(window, from_ms, now_ms)
    }

    /// The user chose to have this window recorded too. Possible only while recording is
    /// suspended because another window is active. Nothing of the window may be looked at before
    /// this is accepted.
    pub fn extend_scope(&self, window: WindowContext, now: Instant) -> Result<(), NotSuspended> {
        let at_ms = self.ms(now);
        let mut live = self.live();
        let outside = PauseReason::Suspended(SuspendReason::OutsideScope);
        if live.gate.state() != SessionState::Paused(outside) {
            return Err(NotSuspended);
        }
        let action = Action::ScopeChange(Box::new(WindowUsed { window }));
        live.queue.push_back(Entry::Action(at_ms, action));
        Ok(())
    }

    /// The user marks this moment, with a label of their own if there is one. Accepts it, or drops
    /// it like `offer` does. `scope_of` says what a screenshot of the window in use shows. The
    /// image is chosen from those taken already. An interaction before it no longer waits for its own.
    pub fn checkpoint(
        &self,
        label: Option<String>,
        scope_of: impl FnOnce(&WindowContext) -> Option<Scope>,
        now: Instant,
    ) -> Result<(), Refused> {
        let at_ms = self.ms(now);
        let mut live = self.live();
        if live.gate.interval().is_none() || live.risk_at(at_ms).is_some() {
            return Err(Refused::NotRecording);
        }
        let Some((window, _)) = live.used.clone() else {
            return Err(Refused::NotRecording);
        };
        let (image, finished) = live.frames.checkpoint(at_ms, scope_of(&window));
        live.queue_finished(finished);
        live.require_room(at_ms)?;
        let entry = Entry::Checkpoint {
            at_ms,
            label,
            window,
            image,
        };
        live.wait(at_ms, entry, false);
        Ok(())
    }

    /// Says what was pressed. What the window shows from then on is no longer the result of the
    /// interaction before. Refused if recording broke off since the press. Returns whether there
    /// is something to save.
    pub fn hold(&self, press: Press, held: Held) -> Result<bool, Refused> {
        let mut live = self.live();
        live.gate
            .admit(press.during)
            .map_err(|NotRecording| Refused::NotRecording)?;
        live.used(press.at_ms);
        let finished = live.frames.hold(press.at_ms, held);
        Ok(live.queue_finished(finished))
    }

    /// The button is still down and has moved far enough for a drag. `to` is relative to the
    /// window, and `None` outside it. Does nothing if recording broke off since the press.
    /// Returns whether there is something to save.
    pub fn drag_to(&self, press: Press, at: Instant, to: Option<Point>) -> bool {
        let at_ms = self.ms(at);
        let mut live = self.live();
        if live.gate.admit(press.during).is_err() {
            return false;
        }
        live.used(at_ms);
        let finished = live.frames.drag_to(press.at_ms, at_ms, to);
        live.queue_finished(finished)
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

    /// Completes the interaction that waits for its image from afterwards, if that is known by now,
    /// and accepts the checkpoints so far for saving.
    /// Call this only if every press so far has been passed on. Returns whether there is
    /// something to save.
    pub fn settle(&self, now: Instant) -> bool {
        let now_ms = self.ms(now);
        let mut live = self.live();
        live.none_before(now_ms);
        let finished = live.frames.settle(now_ms);
        live.queue_finished(finished)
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
        let is_finished = live.queue_finished(finished);
        live.mark_incomplete(from, until, cause) || is_finished
    }

    /// A look at the focus, made between these times, failed. If that goes on, all of that time
    /// is marked as incomplete, in parts, so that a crash loses little of it. Says nothing about
    /// clicks, so one that waits for its image goes on waiting. Returns whether there is
    /// something to save.
    pub fn focus_unchecked(&self, during: Interval, from: Instant, until: Instant) -> bool {
        let (from_ms, until_ms) = (self.ms(from), self.ms(until));
        let mut live = self.live();
        if live.gate.admit(during).is_err() {
            return false;
        }
        let failing = live.focus_failing.get_or_insert(FocusFailing {
            from_ms,
            is_marked: false,
        });
        let from_ms = failing.from_ms;
        if until_ms.saturating_sub(from_ms) < FOCUS_PATIENCE {
            return false;
        }
        *failing = FocusFailing {
            from_ms: until_ms,
            is_marked: true,
        };
        live.mark(from_ms, until_ms, IncompleteCause::CheckFailed)
    }

    /// A look at the focus, begun at `at`, worked. Returns whether there is something to save.
    pub fn focus_checked(&self, during: Interval, at: Instant) -> bool {
        let at_ms = self.ms(at);
        let mut live = self.live();
        live.gate.admit(during).is_ok() && live.end_focus_failure(at_ms)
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

    /// The button was released, which makes it a click, unless it is a drag. Until
    /// `open_until`, another click may make it a double-click. Accepts it, or drops it like
    /// `offer` does. It is saved once its image from afterwards is known.
    pub fn release(
        &self,
        press: Press,
        released: Instant,
        open_until: Instant,
    ) -> Result<(), Refused> {
        let (released_ms, open_until_ms) = (self.ms(released), self.ms(open_until));
        let mut live = self.live();
        live.gate
            .admit(press.during)
            .map_err(|NotRecording| Refused::NotRecording)?;
        live.used(released_ms);
        if !live.frames.is_held(press.at_ms) {
            // What was missed since includes its release, and is marked.
            return Err(Refused::NotRecording);
        }
        // Otherwise it is part of what is waiting, which is still open.
        if !live.frames.is_second_click(press.at_ms) {
            live.admit_press(press)?;
        }
        let finished = live.frames.release(press.at_ms, released_ms, open_until_ms);
        for finished in finished {
            live.queue_finished(Some(finished));
        }
        Ok(())
    }

    /// The scroll that began with `press` is one that is recorded, and has come this far.
    /// Accepts it like `release` does.
    pub fn scroll(
        &self,
        press: Press,
        until: Instant,
        extent: Extent,
        scope: Scope,
        window: WindowContext,
        target: Target,
    ) -> Result<(), Refused> {
        let until_ms = self.ms(until);
        let mut live = self.live();
        live.used(until_ms);
        live.admit_press(press)?;
        let finished = live
            .frames
            .scroll(press.at_ms, until_ms, extent, scope, window, target);
        for finished in finished {
            live.queue_finished(Some(finished));
        }
        Ok(())
    }

    /// More was scrolled between these times. False if this does not belong to a scroll that is
    /// still going on, also because recording broke off.
    pub fn scroll_on(&self, from: Instant, until: Instant, more: Extent) -> bool {
        let (from_ms, until_ms) = (self.ms(from), self.ms(until));
        let mut live = self.live();
        let goes_on = live.frames.scroll_on(from_ms, until_ms, more);
        if goes_on {
            live.used(until_ms);
        }
        goes_on
    }

    /// Accepts a change of focus, or drops it like `offer` does. If a click explains it, only a
    /// text entry is kept, and saved after that click. Otherwise it is an interaction of its
    /// own, and ends the wait for the image from after a click before it. If the control is in
    /// another window than the last one used, the change of window comes first. Returns whether
    /// there is something to save.
    pub fn offer_focus(&self, change: FocusChange) -> Result<bool, Refused> {
        let (from_ms, at_ms) = (self.ms(change.from), self.ms(change.at));
        let mut live = self.live();
        live.gate
            .admit(change.during)
            .map_err(|NotRecording| Refused::NotRecording)?;
        let is_explained = live.frames.explains_focus(from_ms, at_ms);
        let has_entered = live.enter(&change.control.window, at_ms, at_ms)?;
        if live.is_other(&change.control.window) {
            // The user has gone on to another window since this was seen.
            return Err(Refused::NotRecording);
        }
        if is_explained && !change.is_text_entry {
            return Ok(has_entered);
        }
        if !is_explained {
            let finished = live.frames.focus_moved(from_ms, at_ms);
            live.queue_finished(finished);
        }
        live.require_room(at_ms)?;
        let control = Box::new(change.control);
        let action = if change.is_text_entry {
            Action::TextEntry(control)
        } else {
            Action::Focus(control)
        };
        live.wait(at_ms, Entry::Action(at_ms, action), true);
        live.queue_later();
        Ok(!live.queue.is_empty())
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
            let is_step = !matches!(entry, Entry::Change(..) | Entry::Incomplete(..));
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
                    live.later.clear();
                    live.frames.end(0, NoImage::Stopped);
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
            // Whatever this would have become, it is not known.
            if let Some(pressed_ms) = self.frames.undecided() {
                self.mark(pressed_ms, pressed_ms, IncompleteCause::NotInTime);
            }
            // Whatever is reported from now on is not recorded.
            self.none_before(at_ms);
            let reason = match action {
                SessionAction::Stop => NoImage::Stopped,
                _ => NoImage::Paused,
            };
            for finished in self.frames.end(at_ms, reason) {
                self.queue_finished(Some(finished));
            }
            // A press that was never decided leaves nothing behind it to wait for.
            self.queue_later();
            self.end_focus_failure(at_ms);
        } else if self.risk.is_none() {
            self.stretches.push((at_ms, None));
        }
        self.queue.push_back(Entry::Change(action, at_ms));
        Ok(())
    }

    /// Whether this is another window than the last one used. False if none was.
    fn is_other(&self, window: &WindowContext) -> bool {
        let used = self.used.as_ref();
        used.is_some_and(|(used, _)| used.number != window.number)
    }

    fn use_window(&mut self, window: &WindowContext, now_ms: u64) {
        let is_other = self.is_other(window);
        let since = self.used.as_ref().map(|(_, since)| *since);
        let since = since.filter(|_| !is_other).unwrap_or(now_ms);
        self.used = Some((window.clone(), since));
    }

    /// What was seen from `from_ms` on says nothing about a change that was found after that.
    fn enter(
        &mut self,
        window: &WindowContext,
        from_ms: u64,
        now_ms: u64,
    ) -> Result<bool, Refused> {
        if !self.is_other(window) {
            self.use_window(window, now_ms);
            return Ok(false);
        }
        if self
            .used
            .as_ref()
            .is_some_and(|(_, since)| from_ms <= *since)
        {
            return Ok(false);
        }
        let finished = self.frames.focus_moved(now_ms, now_ms);
        let is_finished = self.queue_finished(finished);
        self.require_room(now_ms)?;
        self.use_window(window, now_ms);
        self.wait(now_ms, Entry::Action(now_ms, change_to(window)), true);
        Ok(self.queue_later() || is_finished)
    }

    /// Whether a click, scroll or drag can still be accepted. If not, forgets it.
    fn admit_press(&mut self, press: Press) -> Result<(), Refused> {
        self.admit(press.during, press.at_ms)
            .inspect_err(|_| self.frames.forget_press())
    }

    /// Whether something observed in `during` can still be accepted. Finishes the interaction
    /// before it, so that everything is saved in order.
    fn admit(&mut self, during: Interval, at_ms: u64) -> Result<(), Refused> {
        self.gate
            .admit(during)
            .map_err(|NotRecording| Refused::NotRecording)?;
        let finished = self.frames.next_interaction(at_ms);
        self.queue_finished(finished);
        self.require_room(at_ms)
    }

    fn require_room(&mut self, at_ms: u64) -> Result<(), Refused> {
        if self.queue.len() + self.later.len() >= QUEUE {
            self.mark_incomplete(at_ms, at_ms, IncompleteCause::QueueFull);
            return Err(Refused::QueueFull);
        }
        Ok(())
    }

    /// There is always room, because it was admitted, or there is at most one
    /// that was cut short. Returns whether there is something
    /// to save.
    fn queue_finished(&mut self, finished: Option<Finished>) -> bool {
        let is_finished = finished.is_some();
        if let Some(finished) = finished {
            self.queue_later_before(finished.at_ms);
            self.queue.push_back(Entry::Pointer(Box::new(finished)));
        }
        self.queue_later() || is_finished
    }

    fn wait(&mut self, at_ms: u64, entry: Entry, is_due: bool) {
        let index = self.later.partition_point(|later| later.at_ms <= at_ms);
        let later = Later {
            at_ms,
            entry,
            is_due,
        };
        self.later.insert(index, later);
    }

    /// The pointer was used at `at_ms`. A checkpoint after that may have been made before this was
    /// reported, with an image that is now known to be from before it.
    fn used(&mut self, at_ms: u64) {
        self.frames.used(at_ms);
        for later in self.later.iter_mut().filter(|later| later.at_ms >= at_ms) {
            if let Entry::Checkpoint { image, .. } = &mut later.entry
                && image.is_outdated(at_ms)
            {
                *image = Chosen::Unavailable(NoImage::NotInTime);
            }
        }
    }

    /// Every press from before `at_ms` has been passed on.
    fn none_before(&mut self, at_ms: u64) {
        for later in &mut self.later {
            later.is_due |= later.at_ms <= at_ms;
        }
    }

    /// Queues what need not wait for a click any more. Returns whether there was something.
    fn queue_later(&mut self) -> bool {
        self.queue_later_before(self.frames.unfinished().unwrap_or(u64::MAX))
    }

    fn queue_later_before(&mut self, end_ms: u64) -> bool {
        let waiting = self.later.iter();
        let count = waiting
            .take_while(|later| later.is_due && later.at_ms < end_ms)
            .count();
        let ready = self.later.drain(..count);
        self.queue.extend(ready.map(|later| later.entry));
        count > 0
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
        can_save && self.mark(from_ms, until_ms, cause)
    }

    /// Marks the rest of the time in which looks at the focus failed, if it was long enough to
    /// be marked at all. Returns whether there is something to save.
    fn end_focus_failure(&mut self, at_ms: u64) -> bool {
        self.focus_failing.take().is_some_and(|failing| {
            failing.is_marked
                && at_ms > failing.from_ms
                && self.mark(failing.from_ms, at_ms, IncompleteCause::CheckFailed)
        })
    }

    /// Call this only if the end of the recording is not in the queue yet.
    fn mark(&mut self, from_ms: u64, until_ms: u64, cause: IncompleteCause) -> bool {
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

fn change_to(window: &WindowContext) -> Action {
    let window = window.clone();
    Action::WindowChange(Box::new(WindowUsed { window }))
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
        Entry::Checkpoint {
            at_ms,
            label,
            window,
            image,
        } => {
            let image = save_image(recording, image)?;
            let evidence = image.screenshot().map(|image| image.asset);
            let checkpoint = Checkpoint {
                label,
                window: Some(window),
                image,
            };
            let action = Action::Checkpoint(Box::new(checkpoint));
            let saved = recording.append(at_ms, action, evidence.into_iter().collect());
            saved.map(drop)
        }
        Entry::Pointer(finished) => {
            let before = save_image(recording, finished.before)?;
            let after = save_image(recording, finished.after)?;
            let mut evidence: Vec<AssetId> = [before, after]
                .iter()
                .filter_map(|image| Some(image.screenshot()?.asset))
                .collect();
            evidence.dedup();
            let on = Interaction {
                window: finished.window,
                target: finished.target,
                before,
                after,
            };
            let action = finished.gesture.into_action(on);
            recording.append(finished.at_ms, action, evidence).map(drop)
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

/// The scope can only be extended while recording is suspended because another window is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotSuspended;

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
        Button, Change, CutShort, Gap, Lifecycle, Mapping, ScreenPoint, Screenshot,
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
                action: Action::Checkpoint(Box::new(Checkpoint {
                    label: Some(text.into()),
                    ..Checkpoint::default()
                })),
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
                window: None,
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
            window: ScreenPoint { x: -200.0, y: 40.0 },
            pixels: [shows, 0, 0, 255].repeat(8),
        }
    }

    /// What the pointer is used on.
    fn on() -> (WindowContext, Target) {
        let window = WindowContext {
            app: Some("Fixture".into()),
            title: None,
            number: 1,
        };
        let target = Target::Fallback {
            at: Point { x: 1.0, y: 1.0 },
            secure_field_check: SecureFieldCheck::Unavailable,
        };
        (window, target)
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
            let press = self.press(at, Button::Main, false);
            self.release(press, at + 50)
        }

        /// Presses a button in the window.
        fn press(&self, at: u64, button: Button, is_second: bool) -> Press {
            let press = self.live.press(self.at(at)).unwrap();
            let (window, target) = on();
            let held = Held {
                scope: WINDOW,
                button,
                is_second,
                window,
                target,
                start: Point { x: 1.0, y: 1.0 },
            };
            self.live.hold(press, held).unwrap();
            press
        }

        fn release(&self, press: Press, at: u64) -> Result<(), Refused> {
            self.live.release(press, self.at(at), self.at(at + 500))
        }

        fn drag(&self, press: Press, at: u64, x: f64) {
            let to = Point { x, y: 1.0 };
            self.live.drag_to(press, self.at(at), Some(to));
        }

        fn scroll(&self, at: u64) -> Result<(), Refused> {
            let press = self.live.press_to_scroll(self.at(at)).unwrap();
            let (window, target) = on();
            let extent = Extent::new(0.0, 10.0);
            self.live
                .scroll(press, self.at(at), extent, WINDOW, window, target)
        }

        fn scroll_on(&self, at: u64) -> bool {
            let more = Extent::new(0.0, 10.0);
            self.live.scroll_on(self.at(at), self.at(at), more)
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
                let press = test.press(2050, Button::Main, false);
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
        /// Reports that the focus moved between these times.
        fn focus(&self, from: u64, at: u64, is_text_entry: bool) -> Result<bool, Refused> {
            self.live.offer_focus(FocusChange {
                during: self.live.interval().unwrap(),
                from: self.at(from),
                at: self.at(at),
                control: FocusedControl {
                    window: WindowContext {
                        app: Some("Fixture".into()),
                        title: None,
                        number: 1,
                    },
                    target: Target::Accessibility {
                        role: "AXTextField".into(),
                        label: None,
                        bounds: None,
                    },
                },
                is_text_entry,
            })
        }

        /// Stops at `at`, and returns the time and kind of every event.
        fn kinds(&self, at: u64) -> Vec<(u64, &'static str)> {
            self.live.stop(self.at(at)).unwrap();
            self.live.save();
            let events = self.open().journal.events.into_iter();
            events
                .map(|event| {
                    let kind = match event.action {
                        Action::Click(_) => "click",
                        Action::DoubleClick(_) => "double-click",
                        Action::RightClick(_) => "right-click",
                        Action::Scroll(_) => "scroll",
                        Action::Drag(_) => "drag",
                        Action::Focus(_) => "focus",
                        Action::TextEntry(_) => "text entry",
                        Action::Checkpoint(_) => "checkpoint",
                        Action::WindowChange(_) => "window",
                        Action::ScopeChange(_) => "scope",
                    };
                    (event.at_ms, kind)
                })
                .collect()
        }
    }

    impl Fixture {
        /// The window has been in use since `at`.
        fn use_window(&self, at: u64) {
            let during = self.live.interval().unwrap();
            let (from, now) = (self.at(at), self.at(at));
            self.live.enter(during, &on().0, from, now).unwrap();
        }

        fn checkpoint(&self, at: u64, label: Option<&str>) -> Result<(), Refused> {
            let label = label.map(str::to_owned);
            self.live.checkpoint(label, |_| Some(WINDOW), self.at(at))
        }
    }

    #[test]
    fn a_checkpoint_is_saved_in_order_with_its_label_and_image() {
        let test = Fixture::new();
        let refused = Err(Refused::NotRecording);
        assert_eq!(test.checkpoint(50, None), refused, "no window is in use");
        test.use_window(100);
        test.sample(700, 750, 4);
        test.click(1000).unwrap();
        test.sample(1100, 1150, 5);
        test.checkpoint(1300, Some("Price shown")).unwrap();
        // Reported late, but it was first.
        assert_eq!(test.focus(1200, 1250, true), Ok(true));
        // The image of this one is too old.
        test.live.check(SAFE, test.at(2200));
        test.checkpoint(2200, None).unwrap();
        assert!(test.live.settle(test.at(2300)));
        test.live.save();
        assert_eq!(test.live.status(test.at(2300)).steps, 4);
        let expected = [
            (1000, "click"),
            (1250, "text entry"),
            (1300, "checkpoint"),
            (2200, "checkpoint"),
        ];
        assert_eq!(test.kinds(2400), expected);
        let session = test.open();
        let events = &session.journal.events;
        let Action::Click(click) = &events[0].action else {
            unreachable!()
        };
        assert!(matches!(click.after, Image::DidNotSettle(_)));
        let checkpoint = |index: usize| match &events[index].action {
            Action::Checkpoint(checkpoint) => checkpoint.clone(),
            other => panic!("{other:?}"),
        };
        let first = checkpoint(2);
        assert_eq!(first.label.as_deref(), Some("Price shown"));
        assert_eq!(first.window, Some(on().0));
        let Image::Captured(image) = first.image else {
            panic!("{first:?}");
        };
        assert_eq!((image.taken_from_ms, image.scope), (1100, WINDOW));
        assert_eq!(events[2].evidence, [image.asset]);
        let second = checkpoint(3);
        assert_eq!(second.image, Image::Unavailable(NoImage::NotInTime));
        assert_eq!(session.workflow.steps().len(), 4);
    }

    #[test]
    fn a_checkpoint_lets_a_press_from_before_it_go_first() {
        // The press is reported before the checkpoint, or only afterwards.
        for is_late in [false, true] {
            let test = Fixture::new();
            test.use_window(100);
            test.live.check(SAFE, test.at(900));
            let early = (!is_late).then(|| test.press(1000, Button::Main, false));
            test.checkpoint(1100, None).unwrap();
            test.live.save();
            assert_eq!(test.live.status(test.at(1100)).steps, 0);
            let press = early.unwrap_or_else(|| test.press(1000, Button::Main, false));
            test.release(press, 1050).unwrap();
            test.live.check(SAFE, test.at(1200));
            assert!(test.live.settle(test.at(1200)));
            let expected = [(1000, "click"), (1100, "checkpoint")];
            assert_eq!(test.kinds(1300), expected, "{is_late}");
        }
    }

    #[test]
    fn a_checkpoint_never_shows_the_window_from_before_the_last_use_of_the_pointer() {
        let image = |test: &Fixture, index: usize| {
            let events = test.open().journal.events;
            events[index].action.images().unwrap().1
        };
        let none = Image::Unavailable(NoImage::NotInTime);
        // The click is reported before the checkpoint, or only afterwards.
        for is_late in [false, true] {
            let test = Fixture::new();
            test.use_window(100);
            test.sample(500, 550, 4);
            if !is_late {
                test.click(600).unwrap();
            }
            test.checkpoint(950, None).unwrap();
            if is_late {
                test.click(600).unwrap();
            }
            // The click no longer waits, which does not make the old image any better.
            test.checkpoint(960, None).unwrap();
            test.sample(1000, 1050, 5);
            test.checkpoint(1100, None).unwrap();
            let expected = [
                (600, "click"),
                (950, "checkpoint"),
                (960, "checkpoint"),
                (1100, "checkpoint"),
            ];
            assert_eq!(test.kinds(1200), expected, "{is_late}");
            assert_eq!([image(&test, 1), image(&test, 2)], [none, none]);
            assert!(matches!(image(&test, 3), Image::Captured(_)));
        }

        // Nor from the middle of a scroll.
        let test = Fixture::new();
        test.use_window(100);
        let press = test.live.press_to_scroll(test.at(600)).unwrap();
        let (window, target) = on();
        let more = Extent::new(0.0, 10.0);
        test.live
            .scroll(press, test.at(600), more, WINDOW, window, target)
            .unwrap();
        test.sample(650, 700, 4);
        assert!(test.live.scroll_on(test.at(800), test.at(800), more));
        test.checkpoint(950, None).unwrap();
        assert_eq!(test.kinds(1200), [(600, "scroll"), (950, "checkpoint")]);
        assert_eq!(image(&test, 1), none);
    }

    #[test]
    fn a_checkpoint_needs_a_recording_and_outlasts_a_pause_after_it() {
        let test = Fixture::new();
        let refused = Err(Refused::NotRecording);
        test.use_window(100);
        test.sample(700, 750, 4);
        test.checkpoint(800, None).unwrap();
        test.live.pause(test.at(900)).unwrap();
        assert_eq!(test.checkpoint(1000, Some(SECRET)), refused);
        test.live.check(SAFE, test.at(1100));
        test.live.resume(test.at(1100)).unwrap();
        // The image from before the pause is gone.
        test.checkpoint(1200, None).unwrap();
        test.live.check(AWAY, test.at(1300));
        assert_eq!(test.checkpoint(1300, Some(SECRET)), refused);
        test.live.check(SAFE, test.at(1400));
        // The checks have stopped, although nobody has noticed yet.
        let late = 1401 + CHECK_LASTS;
        assert_eq!(test.checkpoint(late, Some(SECRET)), refused);
        assert_eq!(
            test.kinds(3000),
            [(800, "checkpoint"), (1200, "checkpoint")]
        );
        assert!(!contains(&test.dir(), SECRET));
        let events = test.open().journal.events;
        let images = events.iter().map(|event| event.action.images().unwrap().1);
        let images: Vec<_> = images.collect();
        assert!(matches!(images[0], Image::Captured(_)));
        assert_eq!(images[1], Image::Unavailable(NoImage::NotInTime));
    }

    #[test]
    fn a_checkpoint_without_room_to_save_it_is_marked() {
        let test = Fixture::new();
        test.use_window(1);
        for at in 0..QUEUE as u64 {
            test.checkpoint(100 + at, None).unwrap();
        }
        assert_eq!(test.checkpoint(500, None), Err(Refused::QueueFull));
        assert_eq!(test.kinds(600).len(), QUEUE);
        assert_eq!(test.open().journal.incomplete[0].start_ms, 500);
    }

    #[test]
    fn a_text_entry_waits_for_the_click_that_led_to_it() {
        let test = Fixture::new();
        test.click(1000).unwrap();
        assert_eq!(test.focus(950, 1100, true), Ok(false));
        test.sample(1200, 1250, 4);
        test.sample(1700, 1750, 4);
        assert!(test.live.settle(test.at(2100)));
        // A focus change that a click explains is left out, others are not.
        test.click(3000).unwrap();
        assert_eq!(test.focus(2950, 3100, false), Ok(false));
        assert_eq!(test.focus(3600, 3700, false), Ok(true));
        assert_eq!(test.focus(3700, 3800, true), Ok(true));
        let expected = [
            (1000, "click"),
            (1100, "text entry"),
            (3000, "click"),
            (3700, "focus"),
            (3800, "text entry"),
        ];
        assert_eq!(test.kinds(4000), expected);
        let Action::Click(click) = &test.open().journal.events[0].action else {
            unreachable!()
        };
        assert!(matches!(click.after, Image::Captured(_)));
    }

    #[test]
    fn a_text_entry_waits_for_a_press_and_is_kept_if_that_was_no_click() {
        let test = Fixture::new();
        let press = test.press(1000, Button::Main, false);
        assert_eq!(test.focus(950, 1100, true), Ok(false));
        test.release(press, 1200).unwrap();
        test.live.pause(test.at(1300)).unwrap();
        test.live.check(SAFE, test.at(1400));
        test.live.resume(test.at(1400)).unwrap();
        test.live.save();
        test.live.press(test.at(2000)).unwrap();
        assert_eq!(test.focus(1950, 2100, true), Ok(false));
        assert!(test.live.forget_press());
        let expected = [(1000, "click"), (1100, "text entry"), (2100, "text entry")];
        assert_eq!(test.kinds(3000), expected);
    }

    #[test]
    fn a_text_entry_without_room_to_save_it_is_marked() {
        let test = Fixture::new();
        for at in 0..QUEUE as u64 {
            test.focus(100 + at, 101 + at, true).unwrap();
        }
        assert_eq!(test.focus(1000, 1001, true), Err(Refused::QueueFull));
        assert_eq!(test.kinds(2000).len(), QUEUE);
        assert_eq!(test.open().journal.incomplete[0].start_ms, 1001);
    }

    #[test]
    fn a_focus_change_reported_after_a_later_click_comes_first_and_leaves_it_waiting() {
        for is_text_entry in [false, true] {
            let test = Fixture::new();
            test.click(1000).unwrap();
            // Seen before the click, but looking it up took until after it.
            assert_eq!(test.focus(950, 990, is_text_entry), Ok(true));
            test.sample(1200, 1250, 4);
            test.sample(1700, 1750, 4);
            assert!(test.live.settle(test.at(2100)));
            let kind = if is_text_entry { "text entry" } else { "focus" };
            assert_eq!(test.kinds(3000), [(990, kind), (1000, "click")]);
            let Action::Click(click) = &test.open().journal.events[1].action else {
                unreachable!()
            };
            assert!(matches!(click.after, Image::Captured(_)), "{click:?}");
        }
    }

    /// The window with this number.
    fn numbered(number: u32) -> WindowContext {
        WindowContext {
            app: Some("Other".into()),
            title: Some(SECRET.into()),
            number,
        }
    }

    impl Fixture {
        /// A check between these times finds this window in use.
        fn enter(&self, number: u32, from: u64, at: u64) -> bool {
            let during = self.live.interval().unwrap();
            let window = numbered(number);
            self.live
                .enter(during, &window, self.at(from), self.at(at))
                .unwrap()
        }

        fn windows(&self) -> Vec<u32> {
            let events = self.open().journal.events.into_iter();
            events
                .filter_map(|event| match event.action {
                    Action::WindowChange(to) => Some(to.window.number),
                    _ => None,
                })
                .collect()
        }
    }

    #[test]
    fn going_to_another_selected_window_is_one_event_and_ends_the_wait_before_it() {
        let test = Fixture::new();
        assert!(!test.enter(1, 100, 110), "the first is no change");
        test.click(1000).unwrap();
        test.sample(1200, 1250, 4);
        assert!(test.enter(2, 1500, 1510));
        for from in [1600, 1700] {
            assert!(!test.enter(2, from, from + 10));
        }
        assert_eq!(test.live.status(test.at(1800)).window.unwrap().number, 2);
        // Away and back does not change it, and neither does going on there after a pause.
        test.live.check(AWAY, test.at(1900));
        test.live.check(SAFE, test.at(2000));
        assert!(!test.enter(2, 2000, 2010));
        // Another selected window is where the user returns to.
        test.live.check(AWAY, test.at(2100));
        test.live.check(SAFE, test.at(2200));
        assert!(test.enter(1, 2200, 2210));
        let expected = [(1000, "click"), (1510, "window"), (2210, "window")];
        assert_eq!(test.kinds(3000), expected);
        assert_eq!(test.windows(), [2, 1]);
        let Action::Click(click) = &test.open().journal.events[0].action else {
            unreachable!()
        };
        assert!(matches!(click.after, Image::DidNotSettle(_)), "{click:?}");
    }

    #[test]
    fn a_press_in_another_window_changes_it_first_and_an_older_check_changes_nothing_back() {
        let test = Fixture::new();
        test.sample(300, 350, 1);
        test.enter(2, 400, 410);
        // The window of `press` is number 1, and the image from before shows it.
        let press = test.live.press(test.at(900)).unwrap();
        let (window, target) = on();
        assert_eq!(
            test.live.enter_by_press(press, &window, test.at(1000)),
            Ok(true)
        );
        let held = Held {
            scope: Scope::Window(2),
            button: Button::Main,
            is_second: false,
            window,
            target,
            start: Point { x: 1.0, y: 1.0 },
        };
        test.live.hold(press, held).unwrap();
        // This check began before the press had its effect.
        assert!(!test.enter(2, 950, 1050));
        assert!(!test.enter(1, 1100, 1110));
        test.release(press, 1150).unwrap();
        assert_eq!(test.kinds(3000), [(900, "window"), (900, "click")]);
        let events = test.open().journal.events;
        let Action::Click(click) = &events[1].action else {
            panic!("{events:?}");
        };
        // The only image from before shows another window.
        assert_eq!(click.before, Image::Unavailable(NoImage::NotInTime));
        assert_eq!(test.windows(), [1]);
        assert!(test.saved().is_empty());
    }

    #[test]
    fn a_window_change_during_a_drag_comes_after_it() {
        let test = Fixture::new();
        test.enter(1, 100, 110);
        let press = test.press(1000, Button::Main, false);
        test.drag(press, 1100, 50.0);
        assert!(!test.enter(2, 1200, 1210), "it waits");
        test.release(press, 1300).unwrap();
        assert_eq!(test.kinds(3000), [(1000, "drag"), (1210, "window")]);
    }

    #[test]
    fn what_waits_for_an_undecided_press_is_saved_before_recording_breaks_off() {
        type BreakOff = fn(&Fixture);
        let breaks: [BreakOff; 3] = [
            |test| test.live.pause(test.at(1300)).unwrap(),
            |test| assert!(test.live.check(AWAY, test.at(1300))),
            |test| test.live.stop(test.at(1300)).unwrap(),
        ];
        for break_off in breaks {
            let test = Fixture::new();
            test.enter(1, 100, 110);
            test.press(1000, Button::Main, false);
            assert!(!test.enter(2, 1200, 1210), "it waits");
            break_off(&test);
            // As the sampling loop goes on doing.
            test.live.settle(test.at(1400));
            test.live.save();
            let status = test.live.status(test.at(1400));
            assert_eq!(status.problem, None);
            assert_ne!(status.state, SessionState::Interrupted);
            if status.state.is_active() {
                test.live.stop(test.at(2000)).unwrap();
                test.live.save();
            }
            let session = test.open();
            assert_eq!(session.summary.state, SessionState::Review);
            let events = &session.journal.events;
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].at_ms, 1210);
            assert_eq!(test.windows(), [2]);
            // The press itself is marked.
            let marked = &session.journal.incomplete[0];
            assert_eq!((marked.start_ms, marked.end_ms), (1000, 1000));
        }
    }

    #[test]
    fn a_text_entry_waiting_for_an_undecided_press_is_saved_when_recording_pauses() {
        let test = Fixture::new();
        test.press(1000, Button::Main, false);
        assert_eq!(test.focus(1100, 1150, true), Ok(false));
        test.live.pause(test.at(1300)).unwrap();
        test.live.settle(test.at(1400));
        test.live.save();
        assert_eq!(test.live.status(test.at(1400)).problem, None);
        assert_eq!(test.kinds(2000), [(1150, "text entry")]);
    }

    #[test]
    fn a_focus_change_in_another_window_changes_it_first_unless_it_is_out_of_date() {
        let test = Fixture::new();
        test.enter(2, 100, 110);
        // The focus is in window 1.
        assert_eq!(test.focus(300, 400, true), Ok(true));
        test.enter(2, 500, 600);
        assert_eq!(test.focus(500, 550, true), Err(Refused::NotRecording));
        let expected = [(400, "window"), (400, "text entry"), (600, "window")];
        assert_eq!(test.kinds(1000), expected);
        assert_eq!(test.windows(), [1, 2]);
    }

    #[test]
    fn the_scope_grows_only_while_suspended_in_another_window() {
        let test = Fixture::new();
        test.enter(1, 100, 110);
        let extend = |ms| test.live.extend_scope(numbered(2), test.at(ms));
        assert_eq!(extend(200), Err(NotSuspended));
        test.live.pause(test.at(300)).unwrap();
        assert_eq!(extend(400), Err(NotSuspended));
        test.live.resume(test.at(500)).unwrap();
        test.live.check(AWAY, test.at(600));
        extend(700).unwrap();
        test.live.save();
        test.live.check(SAFE, test.at(800));
        assert!(test.enter(2, 800, 810));
        assert_eq!(test.kinds(900), [(700, "scope"), (810, "window")]);
        let journal = test.open().journal;
        assert_eq!(journal.gaps().len(), 2);
        // Only that is accepted during a pause.
        assert_eq!(
            test.live.extend_scope(numbered(3), test.at(950)),
            Err(NotSuspended)
        );
        assert!(test.open().workflow.steps().len() == 2);
    }

    impl Fixture {
        /// Looks at the focus every 100 ms, which fails each time.
        fn fail_to_look(&self, from: u64, until: u64) {
            let during = self.live.interval().unwrap();
            for at in (from..=until).step_by(100) {
                self.live.check(SAFE, self.at(at));
                if self.live.focus_unchecked(during, self.at(at), self.at(at)) {
                    self.live.save();
                }
            }
        }

        fn incomplete(&self) -> Vec<(u64, u64)> {
            let parts = self.open().journal.incomplete.into_iter();
            parts
                .inspect(|part| assert_eq!(part.cause, IncompleteCause::CheckFailed))
                .map(|part| (part.start_ms, part.end_ms))
                .collect()
        }
    }

    #[test]
    fn all_of_the_time_in_which_the_focus_is_unknown_is_marked() {
        let test = Fixture::new();
        let during = test.live.interval().unwrap();
        // Too short to matter.
        test.fail_to_look(100, 900);
        assert!(!test.live.focus_checked(during, test.at(1000)));
        test.fail_to_look(2000, 32_400);
        assert!(test.live.focus_checked(during, test.at(32_500)));
        test.live.save();
        // It goes on after a pause, and until the end.
        test.fail_to_look(40_000, 41_500);
        test.live.pause(test.at(41_550)).unwrap();
        assert!(
            !test
                .live
                .focus_unchecked(during, test.at(41_600), test.at(43_000))
        );
        test.live.check(SAFE, test.at(45_000));
        test.live.resume(test.at(45_000)).unwrap();
        test.fail_to_look(45_100, 46_700);
        test.live.stop(test.at(46_750)).unwrap();
        test.live.save();
        let expected = [(2000, 32_500), (40_000, 41_550), (45_100, 46_750)];
        assert_eq!(test.incomplete(), expected);
    }

    #[test]
    fn a_click_keeps_its_image_while_the_focus_is_unknown() {
        let test = Fixture::new();
        test.fail_to_look(900, 900);
        test.click(1000).unwrap();
        test.sample(1200, 1250, 4);
        test.sample(1700, 1750, 4);
        test.fail_to_look(1000, 1900);
        assert!(test.live.settle(test.at(2100)));
        let images = test.images(2200);
        assert!(matches!(images[0].1, Image::Captured(_)), "{images:?}");
        assert_eq!(test.incomplete(), [(900, 2200)]);
    }

    #[test]
    fn each_gesture_is_one_event() {
        let test = Fixture::new();
        test.click(1000).unwrap();
        let second = test.press(1200, Button::Main, true);
        test.release(second, 1250).unwrap();
        let right = test.press(3000, Button::Right, false);
        test.release(right, 3050).unwrap();
        test.scroll(4000).unwrap();
        assert!(test.scroll_on(4400) && test.scroll_on(4800));
        assert!(!test.scroll_on(5300), "that is another one");
        test.scroll(5300).unwrap();
        let press = test.press(6000, Button::Main, false);
        for (at, x) in [(6100, 9.0), (6200, 50.0)] {
            test.drag(press, at, x);
        }
        test.release(press, 6300).unwrap();
        let expected = [
            (1000, "double-click"),
            (3000, "right-click"),
            (4000, "scroll"),
            (5300, "scroll"),
            (6000, "drag"),
        ];
        assert_eq!(test.kinds(9000), expected);
        let journal = test.open().journal;
        assert!(journal.incomplete.is_empty());
        let events = &journal.events;
        assert_eq!(events[2].action.end_ms(), Some(4800));
        assert_eq!(events[4].action.end_ms(), Some(6200));
        assert!(
            events
                .iter()
                .all(|event| event.action.cut_short().is_none())
        );
    }

    /// Stopping reports what was still queued as missed before it ends the recording.
    #[test]
    fn a_scroll_with_missed_input_before_the_stop_is_saved_as_cut_short() {
        let test = Fixture::new();
        test.live.check(SAFE, test.at(900));
        test.scroll(1000).unwrap();
        let cause = IncompleteCause::NotInTime;
        assert!(
            test.live
                .mark_incomplete(test.at(1200), test.at(1300), cause)
        );
        assert!(!test.scroll_on(1250));
        test.live.stop(test.at(1300)).unwrap();
        test.live.save();
        let journal = test.open().journal;
        assert_eq!(journal.events.len(), 1);
        let scroll = &journal.events[0].action;
        assert_eq!(scroll.cut_short(), Some(CutShort::InputMissed));
        assert_eq!(scroll.end_ms(), Some(1000));
        assert_eq!(journal.incomplete.len(), 1);
    }

    /// 200 stands for what is done after recording broke off.
    #[test]
    fn breaking_off_cuts_a_gesture_short_and_keeps_nothing_that_comes_later() {
        let breaks: [BreakOff; 3] = [
            &|live, now| live.pause(now).unwrap(),
            &|live, now| assert!(live.check(AWAY, now)),
            &|live, now| live.stop(now).unwrap(),
        ];
        for (index, break_off) in breaks.into_iter().enumerate() {
            let test = Fixture::new();
            test.live.check(SAFE, test.at(900));
            test.scroll(1000).unwrap();
            let press = test.press(1100, Button::Main, false);
            test.drag(press, 1150, 9.0);
            break_off(&test.live, test.at(1200));
            test.drag(press, 1250, 200.0);
            assert_eq!(test.release(press, 1260), Err(Refused::NotRecording));
            if index < 2 {
                test.live.check(SAFE, test.at(2000));
                let _ = test.live.resume(test.at(2000));
                assert!(test.live.interval().is_some());
                test.drag(press, 2050, 200.0);
                assert_eq!(test.release(press, 2060), Err(Refused::NotRecording));
                // A scroll that goes on is cut short, and a press only marked.
                test.scroll(2100).unwrap();
                test.live.pause(test.at(2300)).unwrap();
                assert!(!test.scroll_on(2310));
                test.live.resume(test.at(2320)).unwrap();
                assert!(!test.scroll_on(2330));
                let press = test.press(2400, Button::Main, false);
                test.live.stop(test.at(2500)).unwrap();
                assert_eq!(test.release(press, 2600), Err(Refused::NotRecording));
            }
            test.live.save();
            let journal = test.open().journal;
            // The press ended the first scroll before the break did.
            assert_eq!(journal.events[0].action.cut_short(), None);
            let Action::Drag(drag) = &journal.events[1].action else {
                panic!("{:?}", journal.events);
            };
            assert_eq!(drag.cut_short, Some(CutShort::BrokeOff));
            assert_eq!((drag.path.len(), drag.path[1].x), (2, 9.0));
            assert_eq!(drag.end_ms, 1150);
            assert!(matches!(drag.on.after, Image::Unavailable(_)));
            if index < 2 {
                let scroll = &journal.events[2].action;
                assert_eq!(scroll.cut_short(), Some(CutShort::BrokeOff));
                assert_eq!(scroll.end_ms(), Some(2100));
                let marked = Incomplete {
                    start_ms: 2400,
                    end_ms: 2400,
                    cause: IncompleteCause::NotInTime,
                };
                assert_eq!(journal.incomplete, [marked]);
                assert_eq!(journal.events.len(), 3);
            }
            assert!(!contains(&test.dir(), "200.0"));
        }
    }
}
