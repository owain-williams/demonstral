//! Which of the sampled frames show the moments before and after a click, scroll
//! or drag, and which of those it is.
//!
//! Frames are only ever in memory here. One is handed out for saving only as evidence; the others are dropped.
//!
//! Times are milliseconds since the recording started. When a frame was taken is known only
//! as a range, so each rule uses the end of the range that could break it. Two things in the
//! same millisecond have no known order, and then the frame does not count.

use std::{
    collections::VecDeque,
    sync::{Arc, Weak},
};

use crate::{
    Button, CutShort, Extent, Frame, Gesture, NoImage, Path, Point, SCROLL_ENDS, Scope, Target,
    WindowContext,
};

/// Most frames in memory at once, including one being taken and those not saved yet.
pub const MOST_FRAMES: usize = 3;
/// How old an image from before an interaction may be.
const BEFORE: u64 = 1000;
/// How long an interaction may take to show its result.
const SETTLE: u64 = 2000;
/// How soon after a click the keyboard focus moves if the click moved it.
const FOCUS_FOLLOWS: u64 = 500;
/// `SCROLL_ENDS` in milliseconds.
const SCROLL: u64 = SCROLL_ENDS.as_millis() as u64;
/// How long after a frame it is certain that a click made before it has been reported, unless
/// it is known to be waiting. Covers the time until a failing observer is noticed.
const REPORTED: u64 = 250;

/// Evidence chosen for an interaction, with pixels that are still to be saved.
#[derive(Clone, Debug, PartialEq)]
pub enum Chosen {
    Captured(Arc<Frame>),
    DidNotSettle(Arc<Frame>),
    Unavailable(NoImage),
}

impl Chosen {
    /// Whether this is an image that does not show what the window became at `at_ms`.
    pub fn is_outdated(&self, at_ms: u64) -> bool {
        match self {
            Self::Captured(frame) | Self::DidNotSettle(frame) => frame.taken_from_ms <= at_ms,
            Self::Unavailable(_) => false,
        }
    }
}

/// Something done with the pointer, with all of its evidence.
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub at_ms: u64,
    pub window: WindowContext,
    pub target: Target,
    pub before: Chosen,
    pub after: Chosen,
    pub gesture: Gesture,
}

/// What a button was pressed on.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    /// The window it is in.
    pub scope: Scope,
    pub button: Button,
    /// macOS counts this press as the second of a double-click.
    pub is_second: bool,
    pub window: WindowContext,
    pub target: Target,
    /// Relative to the window.
    pub start: Point,
}

/// A button is down, or a scroll is being looked at.
struct Pressed {
    at_ms: u64,
    /// The last frame from before it of each window. Only a look can tell which one was pressed.
    before: Vec<Arc<Frame>>,
    /// Why there is no image from before it, if none of them shows its window.
    missing: NoImage,
    is_scroll: bool,
    /// Known once it was looked at.
    held: Option<Held>,
    /// Known once it has moved far enough to be a drag.
    drag: Option<Dragging>,
}

struct Dragging {
    path: Path,
    /// When the last point of the path was reached.
    end_ms: u64,
    cut_short: Option<CutShort>,
}

/// Something that has no image from after it yet.
struct Awaiting {
    at_ms: u64,
    scope: Scope,
    before: Chosen,
    /// When the button was released, or when it was last scrolled.
    released_ms: u64,
    window: WindowContext,
    target: Target,
    gesture: Gesture,
    /// Until then, it may turn out to go on: as a double-click, or as the same scroll.
    open_until_ms: u64,
    /// The first frame that was the same as the one before it, both after the release.
    settled: Option<Arc<Frame>>,
    /// Set for a click while the second press of what may be a double-click is held: the image
    /// from after it if that becomes something else.
    otherwise: Option<Chosen>,
}

#[derive(Default)]
pub struct Frames {
    /// Oldest first.
    samples: VecDeque<Arc<Frame>>,
    /// Every frame that may still be in memory anywhere.
    in_memory: Vec<Weak<Frame>>,
    /// Why the last attempt gave no frame.
    problem: Option<NoImage>,
    pressed: Option<Pressed>,
    awaiting: Option<Awaiting>,
    /// When interactions were missed. This can be reported before a click that came earlier.
    missed: Vec<u64>,
    /// When the user made checkpoints. This too can be known before a click that came earlier.
    checkpoints: Vec<u64>,
    /// When the pointer was last used in a selected window, as far as is known.
    used_ms: Option<u64>,
}

impl Frames {
    /// Makes room for one more frame, dropping the oldest samples. False if too many are
    /// waiting to be saved.
    pub fn make_room(&mut self) -> bool {
        loop {
            self.in_memory.retain(|frame| frame.strong_count() > 0);
            if self.in_memory.len() < MOST_FRAMES {
                return true;
            }
            if self.samples.pop_front().is_none() {
                self.problem = Some(NoImage::Busy);
                return false;
            }
        }
    }

    /// Adds the frame that `make_room` was called for.
    pub fn add(&mut self, frame: Frame) {
        let frame = Arc::new(frame);
        self.in_memory.push(Arc::downgrade(&frame));
        self.samples.push_back(frame);
        self.problem = None;
        self.look_for_settled();
    }

    /// No frame could be taken.
    pub fn failed(&mut self, reason: NoImage) {
        self.problem = Some(reason);
    }

    /// A button was pressed. Keeps the last frame of each window from before that.
    pub fn press(&mut self, at_ms: u64) {
        self.begin(at_ms, false);
    }

    /// The same for the start of a scroll.
    pub fn press_to_scroll(&mut self, at_ms: u64) {
        self.begin(at_ms, true);
    }

    fn begin(&mut self, at_ms: u64, is_scroll: bool) {
        let mut before: Vec<Arc<Frame>> = Vec::new();
        for frame in self.recent(at_ms) {
            let is_known = before.iter().any(|on| on.shot.scope == frame.shot.scope);
            if !is_known {
                before.push(frame.clone());
            }
        }
        self.pressed = Some(Pressed {
            at_ms,
            before,
            missing: self.problem.unwrap_or(NoImage::NotInTime),
            is_scroll,
            held: None,
            drag: None,
        });
    }

    /// The frames that show the moment before `at_ms`, latest first.
    fn recent(&self, at_ms: u64) -> impl Iterator<Item = &Arc<Frame>> {
        self.samples.iter().rev().filter(move |frame| {
            frame.taken_until_ms < at_ms && at_ms - frame.taken_from_ms <= BEFORE
        })
    }

    /// The pointer was pressed, moved while held, released or scrolled at `at_ms`. What was taken
    /// before that does not show the window as it is since.
    pub fn used(&mut self, at_ms: u64) {
        self.used_ms = self.used_ms.max(Some(at_ms));
    }

    /// The user marked this moment. Returns the image of the window at that moment, and what was
    /// waiting, which this ends like any other interaction. A frame from before the last use of the
    /// pointer does not count. One that is reported only later has to be checked with
    /// `Chosen::is_outdated`.
    pub fn checkpoint(&mut self, at_ms: u64, scope: Option<Scope>) -> (Chosen, Option<Finished>) {
        let used_ms = self.used_ms;
        let is_shown = |frame: &&Arc<Frame>| {
            Some(frame.shot.scope) == scope
                && used_ms.is_none_or(|used_ms| frame.taken_from_ms > used_ms)
        };
        let shown = self.recent(at_ms).find(is_shown).cloned();
        let image = match shown {
            Some(frame) => Chosen::Captured(frame),
            None => Chosen::Unavailable(self.problem.unwrap_or(NoImage::NotInTime)),
        };
        self.checkpoints.push(at_ms);
        (image, self.next_interaction(at_ms))
    }

    /// The press or scroll turned out not to be one that is recorded.
    pub fn forget_press(&mut self) {
        self.pressed = None;
    }

    /// Says what was pressed at `at_ms`. That changes the window, whatever it becomes, so it ends
    /// the wait of what came before, which is returned. Only a click still waits if this may make
    /// it a double-click.
    pub fn hold(&mut self, at_ms: u64, held: Held) -> Option<Finished> {
        let is_second = held.is_second;
        if let Some(pressed) = self.pressed.as_mut().filter(|p| p.at_ms == at_ms) {
            pressed.before.retain(|on| on.shot.scope == held.scope);
            pressed.held = Some(held);
        }
        let click = self.awaiting.as_ref();
        if let Some(click) = click.filter(|on| is_second && on.gesture == Gesture::Click) {
            let after = self.after(click, at_ms);
            self.awaiting.as_mut()?.otherwise = Some(after);
            return None;
        }
        self.next_interaction(at_ms)
    }

    /// The button pressed at `pressed_ms` is still down and has moved far enough for a drag.
    /// `to` is relative to the window, and `None` outside it, where a drag is not followed.
    /// Returns a click before it that is now known not to be half of a double-click.
    pub fn drag_to(&mut self, pressed_ms: u64, at_ms: u64, to: Option<Point>) -> Option<Finished> {
        let pressed = self.pressed.as_mut()?;
        let held = pressed.held.as_ref()?;
        if pressed.at_ms != pressed_ms {
            return None;
        }
        let drag = pressed.drag.get_or_insert_with(|| Dragging {
            path: Path::new(held.start),
            end_ms: pressed_ms,
            cut_short: None,
        });
        match to {
            // Not even if the pointer comes back.
            _ if drag.cut_short.is_some() => {}
            Some(to) => {
                drag.path.push(to);
                drag.end_ms = at_ms;
            }
            None => drag.cut_short = Some(CutShort::LeftWindow),
        }
        self.next_interaction(pressed_ms)
    }

    /// Whether this press is still going on, as far as is known.
    pub fn is_held(&self, at_ms: u64) -> bool {
        let pressed = self.pressed.as_ref();
        pressed.is_some_and(|on| on.at_ms == at_ms && on.held.is_some())
    }

    /// Whether releasing the button now would make what is waiting a double-click.
    pub fn is_second_click(&self, at_ms: u64) -> bool {
        let pressed = self.pressed.as_ref();
        let pressed = pressed.is_some_and(|on| on.at_ms == at_ms && on.drag.is_none());
        let awaiting = self.awaiting.as_ref();
        pressed && awaiting.is_some_and(|first| first.otherwise.is_some())
    }

    /// The button pressed at `at_ms` was released. Until `open_until_ms`, another click may make
    /// it a double-click. Returns what is finished, in order: what was still waiting, and this
    /// itself if something else is known to have followed it.
    pub fn release(&mut self, at_ms: u64, released_ms: u64, open_until_ms: u64) -> Vec<Finished> {
        let mut finished = Vec::new();
        let is_this = |pressed: &mut Pressed| pressed.at_ms == at_ms && pressed.held.is_some();
        let Some(mut pressed) = self.pressed.take_if(is_this) else {
            debug_assert!(false, "a release without its press");
            return finished;
        };
        let held = pressed.held.take().expect("checked above");
        let gesture = match (pressed.drag.take(), held.button) {
            (Some(drag), button) => drag.finish(button),
            (None, Button::Right) => Gesture::RightClick,
            (None, Button::Main) => {
                let first = self.awaiting.as_mut();
                if let Some(first) = first.filter(|first| first.otherwise.is_some()) {
                    first.gesture = Gesture::DoubleClick;
                    first.released_ms = released_ms;
                    first.open_until_ms = released_ms;
                    first.settled = None;
                    first.otherwise = None;
                    let began_ms = first.at_ms;
                    finished.extend(self.now_awaiting(began_ms));
                    return finished;
                }
                Gesture::Click
            }
        };
        finished.extend(self.next_interaction(at_ms));
        let open_until_ms = if gesture == Gesture::Click {
            open_until_ms
        } else {
            released_ms
        };
        self.awaiting = Some(Awaiting {
            at_ms,
            scope: held.scope,
            before: pressed.before(held.scope),
            released_ms,
            window: held.window,
            target: held.target,
            gesture,
            open_until_ms,
            settled: None,
            otherwise: None,
        });
        finished.extend(self.now_awaiting(at_ms));
        finished
    }

    /// The scroll that began at `at_ms` is one that is recorded, and has come this far. Returns
    /// the same as `release`.
    pub fn scroll(
        &mut self,
        at_ms: u64,
        end_ms: u64,
        extent: Extent,
        scope: Scope,
        window: WindowContext,
        target: Target,
    ) -> Vec<Finished> {
        let mut finished = Vec::new();
        finished.extend(self.next_interaction(at_ms));
        let is_this = |pressed: &mut Pressed| pressed.at_ms == at_ms && pressed.is_scroll;
        let Some(pressed) = self.pressed.take_if(is_this) else {
            debug_assert!(false, "a scroll without its start");
            return finished;
        };
        self.awaiting = Some(Awaiting {
            at_ms,
            scope,
            before: pressed.before(scope),
            released_ms: end_ms,
            window,
            target,
            gesture: Gesture::Scroll {
                end_ms,
                extent,
                cut_short: None,
            },
            open_until_ms: end_ms + SCROLL,
            settled: None,
            otherwise: None,
        });
        finished.extend(self.now_awaiting(at_ms));
        finished
    }

    /// More was scrolled between these times. False if no scroll is going on that this belongs to.
    pub fn scroll_on(&mut self, from_ms: u64, until_ms: u64, more: Extent) -> bool {
        let Some(awaiting) = &mut self.awaiting else {
            return false;
        };
        let Gesture::Scroll { end_ms, extent, .. } = &mut awaiting.gesture else {
            return false;
        };
        if from_ms >= awaiting.open_until_ms {
            return false;
        }
        extent.add(more);
        *end_ms = until_ms.max(*end_ms);
        awaiting.released_ms = *end_ms;
        awaiting.open_until_ms = *end_ms + SCROLL;
        // It showed a moment in the middle.
        awaiting.settled = None;
        true
    }

    /// Something new is waiting. Finishes it if something later was missed, or if a checkpoint is
    /// known to have followed it.
    fn now_awaiting(&mut self, at_ms: u64) -> Option<Finished> {
        self.look_for_settled();
        self.missed.retain(|missed| *missed > at_ms);
        let released_ms = self.awaiting.as_ref()?.released_ms;
        self.checkpoints.retain(|at| *at > released_ms);
        let missed = self.missed.iter().min().copied();
        let checkpoint = self.checkpoints.iter().min().copied();
        match (missed, checkpoint) {
            (missed, Some(at)) if missed.is_none_or(|missed| at < missed) => {
                self.next_interaction(at)
            }
            (missed, _) => self.finish_missed(missed?),
        }
    }

    /// Something else was done at `at_ms`, so later frames do not show the result of what is
    /// waiting.
    pub fn next_interaction(&mut self, at_ms: u64) -> Option<Finished> {
        let mut awaiting = self.awaiting.take()?;
        let otherwise = awaiting.otherwise.take();
        let after = otherwise.unwrap_or_else(|| self.after(&awaiting, at_ms));
        Some(awaiting.finish(after))
    }

    /// The best image of the result if the next interaction came at `at_ms`.
    fn after(&self, awaiting: &Awaiting, at_ms: u64) -> Chosen {
        let settled = awaiting.settled.clone();
        match settled.filter(|frame| frame.taken_until_ms < at_ms) {
            Some(frame) => Chosen::Captured(frame),
            None => match self.latest(awaiting, at_ms) {
                Some(frame) => Chosen::DidNotSettle(frame),
                None => Chosen::Unavailable(NoImage::NextInteraction),
            },
        }
    }

    /// The time of the oldest interaction that is not finished. Whatever comes after it has
    /// to wait for it, so that everything is saved in order.
    pub fn unfinished(&self) -> Option<u64> {
        let pressed = self.pressed.as_ref().map(|pressed| pressed.at_ms);
        let awaiting = self.awaiting.as_ref().map(|awaiting| awaiting.at_ms);
        pressed.into_iter().chain(awaiting).min()
    }

    /// Whether a click or press explains that the focus moved, some time after `from_ms` and
    /// before `at_ms`. If not, it is an interaction of its own. A scroll never explains it.
    pub fn explains_focus(&self, from_ms: u64, at_ms: u64) -> bool {
        let explains = |pressed_ms: u64, released_ms: u64| {
            pressed_ms <= at_ms && from_ms <= released_ms + FOCUS_FOLLOWS
        };
        let pressed = self.pressed.as_ref().filter(|pressed| !pressed.is_scroll);
        let awaiting = self.awaiting.as_ref();
        let awaiting = awaiting.filter(|on| !matches!(on.gesture, Gesture::Scroll { .. }));
        pressed.is_some_and(|pressed| explains(pressed.at_ms, at_ms))
            || awaiting.is_some_and(|on| explains(on.at_ms, on.released_ms))
    }

    /// The focus moved at `at_ms`, and was last known to be elsewhere at `from_ms`. No click
    /// explains that, so it ends the wait of what came before it. A click after it goes on
    /// waiting.
    pub fn focus_moved(&mut self, from_ms: u64, at_ms: u64) -> Option<Finished> {
        let awaiting = self.awaiting.as_ref()?;
        if awaiting.at_ms > at_ms {
            return None;
        }
        self.next_interaction(from_ms)
    }

    /// Interactions may have been missed from `from_ms` on. If a button was pressed after that,
    /// its release is among them.
    pub fn missed(&mut self, from_ms: u64) -> Option<Finished> {
        if !self.missed.contains(&from_ms) {
            self.missed.push(from_ms);
        }
        let is_lost = |pressed: &mut Pressed| pressed.held.is_some() && pressed.at_ms >= from_ms;
        let lost = self.pressed.take_if(is_lost);
        let is_second = lost.is_some_and(|pressed| pressed.held.is_some_and(|held| held.is_second));
        let awaiting = self.awaiting.as_mut();
        if let Some(first) = awaiting.filter(|_| is_second) {
            // Something may have come before that press too.
            first.otherwise = None;
        }
        self.finish_missed(from_ms)
    }

    /// Finishes what is waiting, because input was missed from `from_ms` on.
    fn finish_missed(&mut self, from_ms: u64) -> Option<Finished> {
        if let Some(awaiting) = &mut self.awaiting {
            awaiting.cut_scroll_short(from_ms, CutShort::InputMissed);
        }
        self.next_interaction(from_ms)
    }

    /// Finishes what is waiting, if its result is known by now. Call this only if no
    /// press or scroll is waiting to be reported.
    pub fn settle(&mut self, now_ms: u64) -> Option<Finished> {
        let awaiting = self.awaiting.as_ref()?;
        if awaiting.otherwise.is_some() || awaiting.open_until_ms + REPORTED > now_ms {
            return None;
        }
        let deadline = awaiting.released_ms + SETTLE;
        let after = if let Some(frame) = &awaiting.settled {
            if frame.taken_until_ms + REPORTED > now_ms {
                return None;
            }
            Chosen::Captured(frame.clone())
        } else if deadline + REPORTED > now_ms {
            return None;
        } else if let Some(frame) = self.latest(awaiting, deadline + 1) {
            Chosen::DidNotSettle(frame)
        } else {
            Chosen::Unavailable(self.problem.unwrap_or(NoImage::NotInTime))
        };
        Some(self.awaiting.take()?.finish(after))
    }

    /// When a button was pressed that is still down, unless it is known to be a drag. What it
    /// would have become is not known.
    pub fn undecided(&self) -> Option<u64> {
        let pressed = self.pressed.as_ref();
        let pressed = pressed.filter(|on| on.held.is_some() && on.drag.is_none());
        pressed.map(|pressed| pressed.at_ms)
    }

    /// Recording broke off at `at_ms`. Forgets every frame, and finishes what is waiting or going
    /// on, with `reason` in place of its image.
    pub fn end(&mut self, at_ms: u64, reason: NoImage) -> Vec<Finished> {
        let awaiting = self.awaiting.take();
        let pressed = self.pressed.take();
        *self = Self {
            // They may still be waiting to be saved.
            in_memory: std::mem::take(&mut self.in_memory),
            ..Self::default()
        };
        let awaiting = awaiting.map(|mut awaiting| {
            awaiting.cut_scroll_short(at_ms, CutShort::BrokeOff);
            awaiting.finish(Chosen::Unavailable(reason))
        });
        let dragged = pressed.and_then(|mut pressed| {
            let (held, mut drag) = (pressed.held.take()?, pressed.drag.take()?);
            drag.cut_short.get_or_insert(CutShort::BrokeOff);
            Some(Finished {
                at_ms: pressed.at_ms,
                window: held.window,
                target: held.target,
                before: pressed.before(held.scope),
                after: Chosen::Unavailable(reason),
                gesture: drag.finish(held.button),
            })
        });
        awaiting.into_iter().chain(dragged).collect()
    }

    /// The last frame from after an interaction, and before `end_ms`.
    fn latest(&self, awaiting: &Awaiting, end_ms: u64) -> Option<Arc<Frame>> {
        let mut samples = self.samples.iter().rev();
        samples
            .find(|frame| awaiting.is_after(frame) && frame.taken_until_ms < end_ms)
            .cloned()
    }

    fn look_for_settled(&mut self) {
        let Some(awaiting) = &mut self.awaiting else {
            return;
        };
        if awaiting.settled.is_some() {
            return;
        }
        let pairs = self.samples.iter().zip(self.samples.iter().skip(1));
        awaiting.settled = pairs
            .filter(|(first, second)| awaiting.is_after(first) && awaiting.is_after(second))
            .find(|(first, second)| first.shot == second.shot)
            .map(|(_, second)| second.clone());
    }
}

impl Pressed {
    /// The image from before it, if there is one of the window that it was in. One of another
    /// window never counts.
    fn before(&self, scope: Scope) -> Chosen {
        let mut before = self.before.iter();
        before
            .find(|frame| frame.shot.scope == scope)
            .map_or(Chosen::Unavailable(self.missing), |frame| {
                Chosen::Captured(frame.clone())
            })
    }
}

impl Dragging {
    fn finish(self, button: Button) -> Gesture {
        Gesture::Drag {
            button,
            end_ms: self.end_ms,
            path: self.path.into_points(),
            cut_short: self.cut_short,
        }
    }
}

impl Awaiting {
    /// Whether a frame shows the window that was used, afterwards and in time.
    fn is_after(&self, frame: &Frame) -> bool {
        frame.shot.scope == self.scope
            && frame.taken_from_ms > self.released_ms
            && frame.taken_until_ms <= self.released_ms + SETTLE
    }

    /// Nothing is known from `at_ms` on. A scroll that had not ended by then may have gone on.
    fn cut_scroll_short(&mut self, at_ms: u64, why: CutShort) {
        if let Gesture::Scroll { cut_short, .. } = &mut self.gesture
            && at_ms < self.open_until_ms
        {
            *cut_short = Some(why);
        }
    }

    fn finish(self, after: Chosen) -> Finished {
        Finished {
            at_ms: self.at_ms,
            window: self.window,
            target: self.target,
            before: self.before,
            after,
            gesture: self.gesture,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mapping, Point, ScreenPoint, SecureFieldCheck, Shot};

    const WINDOW: Scope = Scope::Window(1);
    const OTHER: Scope = Scope::Window(2);
    const START: Point = Point { x: 1.0, y: 1.0 };

    /// A frame of `scope`, with one pixel that tells what it shows.
    fn frame(scope: Scope, from: u64, until: u64, shows: u8) -> Frame {
        Frame {
            shot: Shot {
                scope,
                width: 1,
                height: 1,
                mapping: Mapping {
                    origin: ScreenPoint { x: 0.0, y: 0.0 },
                    scale: 1.0,
                },
                window: ScreenPoint { x: 0.0, y: 0.0 },
                pixels: vec![shows; 4],
            },
            taken_from_ms: from,
            taken_until_ms: until,
        }
    }

    /// Samples the window at these times, each with what it shows.
    fn sample(frames: &mut Frames, samples: &[(u64, u8)]) {
        for &(at, shows) in samples {
            assert!(frames.make_room());
            frames.add(frame(WINDOW, at, at + 100, shows));
        }
    }

    fn click(frames: &mut Frames, at: u64, released: u64) -> Vec<Finished> {
        let mut finished = Vec::from_iter(press(frames, at, Button::Main, false));
        finished.extend(frames.release(at, released, released));
        finished
    }

    fn press(frames: &mut Frames, at: u64, button: Button, is_second: bool) -> Option<Finished> {
        frames.press(at);
        let held = Held {
            scope: WINDOW,
            button,
            is_second,
            window: window(),
            target: target(),
            start: START,
        };
        frames.hold(at, held)
    }

    /// Recording ends at `at`, with one thing waiting.
    fn end(frames: &mut Frames, at: u64, reason: NoImage) -> Finished {
        let [finished] = <[_; 1]>::try_from(frames.end(at, reason)).unwrap();
        finished
    }

    fn window() -> WindowContext {
        WindowContext {
            app: Some("Fixture".into()),
            title: None,
            number: 1,
        }
    }

    fn target() -> Target {
        Target::Fallback {
            at: Point { x: 1.0, y: 1.0 },
            secure_field_check: SecureFieldCheck::Unavailable,
        }
    }

    /// The image from before a click at `at`, as what it shows.
    fn before(taken: &[Frame], at: u64) -> Result<u8, NoImage> {
        let mut frames = Frames::default();
        for frame in taken {
            assert!(frames.make_room());
            frames.add(frame.clone());
        }
        assert!(click(&mut frames, at, at).is_empty());
        shown(&end(&mut frames, 9000, NoImage::Stopped).before)
    }

    fn shown(chosen: &Chosen) -> Result<u8, NoImage> {
        match chosen {
            Chosen::Captured(frame) => Ok(frame.shot.pixels[0]),
            Chosen::DidNotSettle(_) => panic!("{chosen:?}"),
            Chosen::Unavailable(reason) => Err(*reason),
        }
    }

    #[test]
    fn the_latest_frame_from_before_the_press_is_the_one_before() {
        let taken = [frame(WINDOW, 100, 200, 1), frame(WINDOW, 600, 700, 2)];
        assert_eq!(before(&taken, 900), Ok(2));
        assert_eq!(before(&taken, 650), Ok(1));
    }

    #[test]
    fn another_window_a_late_frame_or_an_old_one_is_never_before() {
        let none = Err(NoImage::NotInTime);
        assert_eq!(before(&[], 900), none);
        assert_eq!(before(&[frame(OTHER, 600, 700, 1)], 900), none);
        // Taken after the press, during it, and finished in the same millisecond.
        for from in [901, 850, 800] {
            let taken = [frame(WINDOW, from, from + 100, 1)];
            assert_eq!(before(&taken, 900), none, "{from}");
        }
        // Exactly a second old, and older. The age counts from when it was asked for.
        let taken = [frame(WINDOW, 600, 700, 1)];
        assert_eq!(before(&taken, 1600), Ok(1));
        assert_eq!(before(&taken, 1601), none);
        assert_eq!(before(&taken, 1700), none);
        // None of them hides one that does count.
        let taken = [
            frame(WINDOW, 300, 400, 1),
            frame(OTHER, 500, 600, 2),
            frame(WINDOW, 850, 950, 3),
        ];
        assert_eq!(before(&taken, 900), Ok(1));
    }

    #[test]
    fn a_failure_is_given_as_the_reason() {
        let mut frames = Frames::default();
        frames.failed(NoImage::SystemTooOld);
        click(&mut frames, 500, 500);
        let finished = frames.settle(9000).unwrap();
        assert_eq!(shown(&finished.before), Err(NoImage::SystemTooOld));
        assert_eq!(shown(&finished.after), Err(NoImage::SystemTooOld));
    }

    #[test]
    fn two_matching_frames_in_a_row_are_the_settled_result() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(0, 1), (450, 1)]);
        assert!(click(&mut frames, 1000, 1050).is_empty());
        // Begun before the release, although it looks like the next one.
        sample(&mut frames, &[(1040, 7), (1500, 7), (2000, 8), (2500, 8)]);
        // A click before that frame would have been reported by then.
        assert_eq!(frames.settle(2600 + REPORTED - 1), None);
        let finished = frames.settle(2600 + REPORTED).unwrap();
        let Chosen::Captured(after) = &finished.after else {
            panic!("{finished:?}");
        };
        assert_eq!((after.taken_from_ms, after.shot.pixels[0]), (2500, 8));
        assert_eq!((finished.at_ms, shown(&finished.before)), (1000, Ok(1)));
        assert_eq!(frames.settle(9000), None);
    }

    #[test]
    fn what_keeps_changing_is_labelled_after_two_seconds() {
        let mut frames = Frames::default();
        click(&mut frames, 1000, 1000);
        // The last one is too late, although it matches.
        sample(&mut frames, &[(1500, 1), (2000, 2), (2900, 3), (2950, 3)]);
        assert_eq!(frames.settle(3000 + REPORTED - 1), None);
        let after = frames.settle(3000 + REPORTED).unwrap().after;
        let Chosen::DidNotSettle(frame) = after else {
            panic!("{after:?}");
        };
        assert_eq!(frame.taken_from_ms, 2900);

        // Nothing was taken in time.
        click(&mut frames, 5000, 5000);
        let after = frames.settle(7000 + REPORTED).unwrap().after;
        assert_eq!(after, Chosen::Unavailable(NoImage::NotInTime));
    }

    #[test]
    fn no_frame_from_after_the_next_interaction_is_used() {
        // When the next interaction begins, and what that leaves for the first.
        for (next, expected) in [
            (1550, None),
            (1600, None),
            (1601, Some((1500, false))),
            (2100, Some((1500, false))),
            (2101, Some((2000, true))),
        ] {
            let mut frames = Frames::default();
            click(&mut frames, 1000, 1000);
            sample(&mut frames, &[(1500, 1), (2000, 1), (2500, 1)]);
            let after = frames.next_interaction(next).unwrap().after;
            let used = match &after {
                Chosen::Captured(frame) => Some((frame.taken_from_ms, true)),
                Chosen::DidNotSettle(frame) => Some((frame.taken_from_ms, false)),
                Chosen::Unavailable(reason) => {
                    assert_eq!(*reason, NoImage::NextInteraction);
                    None
                }
            };
            assert_eq!(used, expected, "{next}");
        }
    }

    #[test]
    fn a_missed_interaction_counts_even_if_it_is_reported_before_the_click() {
        let mut frames = Frames::default();
        press(&mut frames, 1000, Button::Main, false);
        assert_eq!(frames.missed(1300), None);
        sample(&mut frames, &[(1400, 1), (1900, 1)]);
        let finished = frames.release(1000, 1050, 1050);
        assert_eq!(finished.len(), 1);
        let after = shown(&finished[0].after);
        assert_eq!(after, Err(NoImage::NextInteraction));
        // It does not affect a click that came later.
        assert!(click(&mut frames, 2100, 2100).is_empty());
    }

    #[test]
    fn a_click_finishes_the_one_before_it() {
        let mut frames = Frames::default();
        click(&mut frames, 1000, 1000);
        let finished = click(&mut frames, 1200, 1200);
        assert_eq!((finished.len(), finished[0].at_ms), (1, 1000));
        assert_eq!(end(&mut frames, 1300, NoImage::Paused).at_ms, 1200);
    }

    #[test]
    fn a_checkpoint_shows_that_moment_and_ends_the_wait_of_the_click_before_it() {
        let mut frames = Frames::default();
        frames.failed(NoImage::Busy);
        let none = Chosen::Unavailable(NoImage::Busy);
        assert_eq!(frames.checkpoint(100, Some(WINDOW)), (none, None));
        sample(&mut frames, &[(500, 1)]);
        click(&mut frames, 1000, 1000);
        sample(&mut frames, &[(1100, 2), (1400, 2)]);
        // The last one is not finished yet at that moment, and none is of the other window.
        assert_eq!(shown(&frames.checkpoint(1450, Some(WINDOW)).0), Ok(2));
        for scope in [Some(OTHER), None] {
            let (image, finished) = frames.checkpoint(1600, scope);
            assert_eq!(shown(&image), Err(NoImage::NotInTime));
            assert_eq!(finished, None, "the first ended it");
        }
        let (too_old, _) = frames.checkpoint(2401, Some(WINDOW));
        assert_eq!(shown(&too_old), Err(NoImage::NotInTime));
    }

    #[test]
    fn a_click_reported_after_a_later_checkpoint_does_not_wait_for_an_image() {
        let mut frames = Frames::default();
        frames.checkpoint(900, None);
        press(&mut frames, 1000, Button::Main, false);
        frames.checkpoint(1200, None);
        sample(&mut frames, &[(1300, 1), (1600, 1)]);
        let finished = frames.release(1000, 1050, 1050);
        assert_eq!(finished.len(), 1);
        let after = shown(&finished[0].after);
        assert_eq!(after, Err(NoImage::NextInteraction));
        // It does not affect a later one, nor one that ended after it.
        assert!(click(&mut frames, 2100, 2100).is_empty());
        press(&mut frames, 3000, Button::Main, false);
        frames.checkpoint(3100, None);
        assert!(frames.release(3000, 3200, 3200).is_empty());
    }

    #[test]
    fn a_break_drops_every_frame_and_gives_the_reason() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(500, 1)]);
        click(&mut frames, 1000, 1000);
        sample(&mut frames, &[(1500, 2), (2000, 2)]);
        let finished = end(&mut frames, 2200, NoImage::Paused);
        assert_eq!(shown(&finished.after), Err(NoImage::Paused));
        assert_eq!(shown(&finished.before), Ok(1));
        assert!(frames.samples.is_empty());
        // Only the one that is evidence is left, until it is saved.
        frames.make_room();
        assert_eq!(frames.in_memory.len(), 1);
        drop(finished);
        frames.make_room();
        assert!(frames.in_memory.is_empty());
        assert_eq!(frames.end(2300, NoImage::Paused), []);
    }

    #[test]
    fn a_press_does_not_outlast_a_break() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(500, 1)]);
        press(&mut frames, 900, Button::Main, false);
        assert_eq!(frames.end(2300, NoImage::Paused), []);
        frames.make_room();
        assert!(frames.in_memory.is_empty());
    }

    #[test]
    fn there_are_never_more_than_three_frames_including_unsaved_ones() {
        let mut frames = Frames::default();
        for at in 0..20 {
            sample(&mut frames, &[(at * 500, at as u8)]);
            assert!(frames.in_memory.len() <= MOST_FRAMES);
        }
        // Evidence that is not saved yet counts too.
        let mut unsaved = Vec::new();
        for click_at in [10_000, 10_600, 11_200] {
            unsaved.extend(click(&mut frames, click_at, click_at));
            if frames.make_room() {
                frames.add(frame(WINDOW, click_at + 100, click_at + 200, 0));
            }
            frames.in_memory.retain(|frame| frame.strong_count() > 0);
            assert!(frames.in_memory.len() <= MOST_FRAMES);
        }
        unsaved.extend(frames.end(12_000, NoImage::Paused));
        assert_eq!(unsaved.len(), 3);
        assert!(!frames.make_room());
        assert_eq!(frames.problem, Some(NoImage::Busy));
        unsaved.clear();
        assert!(frames.make_room());
    }

    fn is_drag(gesture: &Gesture, expected: &[f64], end: u64, cut: Option<CutShort>) -> bool {
        let Gesture::Drag {
            end_ms,
            path,
            cut_short,
            ..
        } = gesture
        else {
            return false;
        };
        let xs: Vec<_> = path.iter().map(|point| point.x).collect();
        xs == expected && *end_ms == end && *cut_short == cut
    }

    const fn to(x: f64) -> Option<Point> {
        Some(Point { x, y: 1.0 })
    }

    #[test]
    fn a_second_click_makes_one_double_click_of_both() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(500, 1)]);
        press(&mut frames, 1000, Button::Main, false);
        // The system waits up to a second for the next click.
        assert!(frames.release(1000, 1050, 2050).is_empty());
        sample(&mut frames, &[(1100, 2), (1300, 2)]);
        assert_eq!(frames.settle(2050 + REPORTED - 1), None);
        assert_eq!(press(&mut frames, 1900, Button::Main, true), None);
        assert_eq!(frames.settle(9000), None, "it is still held");
        assert!(frames.release(1900, 1950, 2950).is_empty());
        sample(&mut frames, &[(2000, 3), (2500, 3)]);
        let finished = frames.settle(2600 + REPORTED).unwrap();
        assert_eq!(finished.gesture, Gesture::DoubleClick);
        assert_eq!(finished.at_ms, 1000);
        assert_eq!(shown(&finished.before), Ok(1));
        assert_eq!(shown(&finished.after), Ok(3));
        assert_eq!(frames.unfinished(), None);

        // Without the first click there is nothing to add it to.
        press(&mut frames, 5000, Button::Main, true);
        frames.release(5000, 5050, 5050);
        let finished = end(&mut frames, 6000, NoImage::Stopped);
        assert_eq!(finished.gesture, Gesture::Click);
    }

    #[test]
    fn a_second_press_that_becomes_a_drag_leaves_the_click_as_it_was() {
        let mut frames = Frames::default();
        click(&mut frames, 1000, 1050);
        sample(&mut frames, &[(1100, 2)]);
        assert_eq!(press(&mut frames, 1300, Button::Main, true), None);
        sample(&mut frames, &[(1400, 3), (1600, 3)]);
        let first = frames.drag_to(1300, 1700, to(9.0)).unwrap();
        assert_eq!(first.gesture, Gesture::Click);
        let Chosen::DidNotSettle(after) = first.after else {
            panic!("{first:?}");
        };
        assert_eq!(after.shot.pixels[0], 2, "from before the second press");
        assert!(frames.release(1300, 1800, 1800).is_empty());
        let drag = end(&mut frames, 1900, NoImage::Stopped);
        assert!(is_drag(&drag.gesture, &[1.0, 9.0], 1700, None), "{drag:?}");
    }

    #[test]
    fn a_right_click_never_joins_another() {
        let mut frames = Frames::default();
        for at in [1000, 1200] {
            let before = press(&mut frames, at, Button::Right, false);
            assert_eq!(before.is_some(), at == 1200);
            assert!(frames.release(at, at + 50, at + 500).is_empty());
        }
        let last = end(&mut frames, 1300, NoImage::Stopped);
        assert_eq!(last.gesture, Gesture::RightClick);
    }

    #[test]
    fn a_drag_is_followed_until_it_leaves_the_window() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(500, 1)]);
        press(&mut frames, 1000, Button::Main, false);
        for (at, x) in [(1100, 5.0), (1200, 30.0), (1300, 20.0)] {
            assert_eq!(frames.drag_to(1000, at, to(x)), None);
        }
        // Of an earlier press.
        assert_eq!(frames.drag_to(900, 1350, to(99.0)), None);
        assert_eq!(frames.drag_to(1000, 1400, None), None);
        assert_eq!(frames.drag_to(1000, 1500, to(10.0)), None);
        frames.release(1000, 1600, 1600);
        // Begun before the release.
        sample(&mut frames, &[(1550, 7), (1700, 8), (2200, 8)]);
        let finished = frames.settle(2300 + REPORTED).unwrap();
        let left = Some(CutShort::LeftWindow);
        let gesture = &finished.gesture;
        assert!(is_drag(gesture, &[1.0, 30.0, 20.0], 1300, left));
        assert_eq!(shown(&finished.before), Ok(1));
        assert_eq!(shown(&finished.after), Ok(8));
    }

    fn start_scroll(frames: &mut Frames, at: u64) -> Vec<Finished> {
        frames.press_to_scroll(at);
        let extent = Extent::new(0.0, 10.0);
        frames.scroll(at, at, extent, WINDOW, window(), target())
    }

    #[test]
    fn a_scroll_ends_after_half_a_second_and_its_image_is_from_after_that() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(500, 1)]);
        assert!(start_scroll(&mut frames, 1000).is_empty());
        let more = Extent::new(0.0, 10.0);
        for at in (1050..=3000).step_by(50) {
            assert!(frames.scroll_on(at, at, more));
        }
        // It stood still in between for long enough to look settled.
        sample(&mut frames, &[(3010, 2), (3200, 2)]);
        assert!(frames.scroll_on(3499, 3499, more));
        assert!(!frames.scroll_on(3999, 3999, more));
        sample(&mut frames, &[(3510, 3), (3700, 3)]);
        assert_eq!(frames.settle(3999 + REPORTED - 1), None);
        let finished = frames.settle(3999 + REPORTED).unwrap();
        let expected = Gesture::Scroll {
            end_ms: 3499,
            extent: Extent::new(0.0, 420.0),
            cut_short: None,
        };
        assert_eq!((finished.at_ms, &finished.gesture), (1000, &expected));
        assert_eq!(shown(&finished.before), Ok(1));
        assert_eq!(shown(&finished.after), Ok(3));
        assert!(!frames.scroll_on(4300, 4300, more));
    }

    #[test]
    fn a_break_cuts_short_what_is_going_on_but_not_what_has_ended() {
        let broke_off = Some(CutShort::BrokeOff);
        for (at, expected) in [(1499, broke_off), (1500, None)] {
            let mut frames = Frames::default();
            start_scroll(&mut frames, 1000);
            let scroll = end(&mut frames, at, NoImage::Paused);
            let Gesture::Scroll { cut_short, .. } = scroll.gesture else {
                panic!("{scroll:?}");
            };
            assert_eq!(cut_short, expected);
            assert!(!frames.scroll_on(1501, 1501, Extent::default()));
        }
        let mut frames = Frames::default();
        click(&mut frames, 1000, 1000);
        press(&mut frames, 1200, Button::Main, false);
        assert_eq!(frames.undecided(), Some(1200));
        frames.drag_to(1200, 1300, to(8.0));
        assert_eq!(frames.undecided(), None);
        let drag = end(&mut frames, 1400, NoImage::Paused);
        assert!(is_drag(&drag.gesture, &[1.0, 8.0], 1300, broke_off));
        assert_eq!(shown(&drag.after), Err(NoImage::Paused));
        assert_eq!(frames.drag_to(1200, 1500, to(9.0)), None);
        assert_eq!(frames.end(1600, NoImage::Paused), []);
    }

    #[test]
    fn missed_input_cuts_a_scroll_short_unless_it_had_ended() {
        let missed = Some(CutShort::InputMissed);
        for (at, expected) in [(1200, missed), (1499, missed), (1500, None)] {
            // Reported after the scroll was looked up, and before.
            for is_early in [false, true] {
                let mut frames = Frames::default();
                let finished = if is_early {
                    frames.press_to_scroll(1000);
                    assert_eq!(frames.missed(at), None);
                    start_scroll(&mut frames, 1000).pop()
                } else {
                    start_scroll(&mut frames, 1000);
                    frames.missed(at)
                };
                let Some(Gesture::Scroll { cut_short, .. }) = finished.map(|on| on.gesture) else {
                    panic!("not finished at {at}");
                };
                assert_eq!(cut_short, expected, "{at} {is_early}");
                assert_eq!(frames.end(at + 1, NoImage::Stopped), []);
            }
        }
        // Another interaction is known to have ended it.
        let mut frames = Frames::default();
        start_scroll(&mut frames, 1000);
        let scroll = press(&mut frames, 1200, Button::Main, false).unwrap();
        assert!(matches!(
            scroll.gesture,
            Gesture::Scroll {
                cut_short: None,
                ..
            }
        ));
    }

    #[test]
    fn a_scroll_does_not_explain_that_the_focus_moved() {
        let mut frames = Frames::default();
        frames.press_to_scroll(1000);
        assert!(!frames.explains_focus(950, 1050));
        start_scroll(&mut frames, 1000);
        assert!(!frames.explains_focus(950, 1050));
        assert_eq!(frames.focus_moved(1040, 1050).unwrap().at_ms, 1000);
    }
}
