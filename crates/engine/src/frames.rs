//! Interactions under way, and which of the sampled frames show the moments before and after
//! each.
//!
//! Frames are only ever in memory here. One is handed out for saving only as the evidence of
//! an interaction; the others are dropped.
//!
//! Times are milliseconds since the recording started. When a frame was taken is known only
//! as a range, so each rule uses the end of the range that could break it. Two things in the
//! same millisecond have no known order, and then the frame does not count.

use std::{
    collections::VecDeque,
    sync::{Arc, Weak},
};

use crate::{Button, DragPath, Extent, Frame, NoImage, Point, Scope, Target, WindowContext};

/// Most frames in memory at once, including one being taken and those not saved yet.
pub const MOST_FRAMES: usize = 3;
/// How long scrolling has to stop before it counts as ended.
pub const SCROLL_ENDS: u64 = 500;
/// How old an image from before an interaction may be.
const BEFORE: u64 = 1000;
/// How long an interaction may take to show its result.
const SETTLE: u64 = 2000;
/// How long after a frame it is certain that any input before it has been reported, unless it
/// is known to be waiting. Covers the time until a failing observer is noticed.
const REPORTED: u64 = 250;

/// Evidence chosen for an interaction, with pixels that are still to be saved.
#[derive(Clone, Debug, PartialEq)]
pub enum Chosen {
    Captured(Arc<Frame>),
    DidNotSettle(Arc<Frame>),
    Unavailable(NoImage),
}

/// Where a press or scroll was found to begin.
#[derive(Clone, Debug, PartialEq)]
pub struct Begun {
    pub window: WindowContext,
    pub target: Target,
    /// Relative to the window.
    pub at: Point,
}

/// What was done, once that is known.
#[derive(Clone, Debug, PartialEq)]
pub enum Gesture {
    Click,
    DoubleClick,
    RightClick,
    Scroll {
        extent: Extent,
        end_ms: u64,
        is_complete: bool,
    },
    Drag {
        button: Button,
        path: DragPath,
        end_ms: u64,
        is_complete: bool,
    },
}

/// An interaction whose evidence is complete.
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub at_ms: u64,
    pub begun: Begun,
    pub gesture: Gesture,
    pub before: Chosen,
    pub after: Chosen,
}

/// What is left of the interactions under way when something ends them.
#[derive(Debug, Default, PartialEq)]
pub struct Closed {
    /// In order.
    pub finished: Vec<Finished>,
    /// When a button was pressed, if it is not known what that became.
    pub cut_off: Option<u64>,
}

/// A button was pressed or scrolling began, but it is not known yet whether that was in the
/// recorded window.
struct Pressed {
    at_ms: u64,
    scope: Scope,
    before: Chosen,
}

/// In the recorded window, and not over yet.
struct Ongoing {
    pressed: Pressed,
    begun: Begun,
    kind: Kind,
    /// The click before this press, if together they may be a double-click.
    first: Option<Finished>,
    /// It is part of what was reported as missed, because its end is.
    is_missed: bool,
}

enum Kind {
    Held(Button),
    Drag {
        button: Button,
        path: DragPath,
        seen_ms: u64,
    },
    Scroll {
        extent: Extent,
        seen_ms: u64,
    },
}

/// Over, but without an image from after it yet.
struct Awaiting {
    pressed: Pressed,
    begun: Begun,
    gesture: Gesture,
    ended_ms: u64,
    /// Until then, it may still turn out to be the first half of a double-click.
    open_until_ms: u64,
    /// The first frame that was the same as the one before it, both from after the end.
    settled: Option<Arc<Frame>>,
    /// The image from after it, once that is certain.
    after: Option<Chosen>,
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
    /// At most one of these two is there, because whatever begins ends what is waiting.
    ongoing: Option<Ongoing>,
    awaiting: Option<Awaiting>,
    /// From when until when interactions were missed. This can be reported before one that came
    /// earlier.
    missed: Vec<(u64, u64)>,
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

    /// A button was pressed or scrolling began. Keeps the last frame from before that.
    pub fn press(&mut self, at_ms: u64, scope: Scope) {
        let before = self
            .samples
            .iter()
            .rev()
            .find(|frame| {
                frame.shot.scope == scope
                    && frame.taken_until_ms < at_ms
                    && at_ms - frame.taken_from_ms <= BEFORE
            })
            .cloned();
        self.pressed = Some(Pressed {
            at_ms,
            scope,
            before: before.map_or_else(
                || Chosen::Unavailable(self.problem.unwrap_or(NoImage::NotInTime)),
                Chosen::Captured,
            ),
        });
    }

    /// The press turned out not to be one that is recorded.
    pub fn forget_press(&mut self) {
        self.pressed = None;
    }

    /// The press at `at_ms` was in the recorded window. Ends everything before it. `follows` is
    /// the time of the click with which this makes a double-click, unless it becomes a drag.
    pub fn hold(
        &mut self,
        at_ms: u64,
        button: Button,
        begun: Begun,
        follows: Option<u64>,
    ) -> Closed {
        let is_second = follows.is_some()
            && self.awaiting.as_ref().is_some_and(|awaiting| {
                awaiting.gesture == Gesture::Click && Some(awaiting.pressed.at_ms) == follows
            });
        let mut closed = self.begin(at_ms, begun, Kind::Held(button));
        if is_second && let Some(ongoing) = &mut self.ongoing {
            ongoing.first = closed.finished.pop();
        }
        closed
    }

    /// The same for scrolling that began at `at_ms`.
    pub fn start_scroll(&mut self, at_ms: u64, begun: Begun) -> Closed {
        let kind = Kind::Scroll {
            extent: Extent::default(),
            seen_ms: at_ms,
        };
        self.begin(at_ms, begun, kind)
    }

    fn begin(&mut self, at_ms: u64, begun: Begun, kind: Kind) -> Closed {
        // Its release was never reported.
        let mut closed = self.cut_off(NoImage::NextInteraction);
        closed.finished.extend(self.next_interaction(at_ms));
        let pressed = self.pressed.take_if(|pressed| pressed.at_ms == at_ms);
        debug_assert!(pressed.is_some(), "an interaction without its press");
        self.ongoing = pressed.map(|pressed| Ongoing {
            pressed,
            begun,
            kind,
            first: None,
            is_missed: false,
        });
        closed
    }

    /// The press at `at_ms` was released without a drag. It may become a double-click for
    /// another `repeat_ms`. Returns it if something else is known to have followed it.
    pub fn click(&mut self, at_ms: u64, ended_ms: u64, repeat_ms: u64) -> Option<Finished> {
        let ongoing = self.ongoing.take_if(|ongoing| {
            ongoing.pressed.at_ms == at_ms && matches!(ongoing.kind, Kind::Held(_))
        })?;
        let mut pressed = ongoing.pressed;
        let mut begun = ongoing.begun;
        let mut open_until_ms = 0;
        let gesture = if let Some(first) = ongoing.first {
            pressed.at_ms = first.at_ms;
            pressed.before = first.before;
            begun = first.begun;
            Gesture::DoubleClick
        } else if matches!(ongoing.kind, Kind::Held(Button::Secondary)) {
            Gesture::RightClick
        } else {
            open_until_ms = ended_ms + repeat_ms + REPORTED;
            Gesture::Click
        };
        self.wait_for_result(pressed, begun, gesture, ended_ms, open_until_ms)
    }

    /// The pointer was moved far enough since the press at `at_ms` for this to be a drag.
    /// Returns a click before it that is now known not to be half of a double-click.
    pub fn drag(&mut self, at_ms: u64, seen_ms: u64, to: Point) -> Option<Finished> {
        let ongoing = self
            .ongoing
            .as_mut()
            .filter(|ongoing| ongoing.pressed.at_ms == at_ms)?;
        match &mut ongoing.kind {
            Kind::Held(button) => {
                ongoing.kind = Kind::Drag {
                    button: *button,
                    path: DragPath::new(ongoing.begun.at, to),
                    seen_ms,
                };
            }
            Kind::Drag {
                path,
                seen_ms: last,
                ..
            } => {
                path.extend(to);
                *last = seen_ms;
            }
            Kind::Scroll { .. } => {}
        }
        ongoing.first.take()
    }

    /// The drag that began at `at_ms` ended. Returns it if something else is known to have
    /// followed it.
    pub fn end_drag(&mut self, at_ms: u64, ended_ms: u64) -> Option<Finished> {
        let ongoing = self.ongoing.take_if(|ongoing| {
            ongoing.pressed.at_ms == at_ms && matches!(ongoing.kind, Kind::Drag { .. })
        })?;
        let Kind::Drag { button, path, .. } = ongoing.kind else {
            return None;
        };
        let gesture = Gesture::Drag {
            button,
            path,
            end_ms: ended_ms,
            is_complete: true,
        };
        self.wait_for_result(ongoing.pressed, ongoing.begun, gesture, ended_ms, 0)
    }

    /// Adds to the scrolling that began at `at_ms`. False if that has ended, so that this is
    /// something new.
    pub fn scroll(&mut self, at_ms: u64, from_ms: u64, until_ms: u64, by: Extent) -> bool {
        match &mut self.ongoing {
            Some(Ongoing {
                pressed,
                kind: Kind::Scroll { extent, seen_ms },
                ..
            }) if pressed.at_ms == at_ms && from_ms < *seen_ms + SCROLL_ENDS => {
                *extent = extent.and(by);
                *seen_ms = until_ms.max(*seen_ms);
                true
            }
            _ => false,
        }
    }

    /// Scrolling stopped long enough ago, or something else was done.
    fn end_scroll(&mut self) -> Option<Finished> {
        let ongoing = self
            .ongoing
            .take_if(|ongoing| matches!(ongoing.kind, Kind::Scroll { .. }))?;
        let Kind::Scroll { extent, seen_ms } = ongoing.kind else {
            return None;
        };
        let gesture = Gesture::Scroll {
            extent,
            end_ms: seen_ms,
            is_complete: true,
        };
        self.wait_for_result(ongoing.pressed, ongoing.begun, gesture, seen_ms, 0)
    }

    fn wait_for_result(
        &mut self,
        pressed: Pressed,
        begun: Begun,
        gesture: Gesture,
        ended_ms: u64,
        open_until_ms: u64,
    ) -> Option<Finished> {
        self.awaiting = Some(Awaiting {
            pressed,
            begun,
            gesture,
            ended_ms,
            open_until_ms,
            settled: None,
            after: None,
        });
        self.look_for_settled();
        // What was missed before the end changes nothing about what is seen after it.
        self.missed.retain(|(_, until_ms)| *until_ms > ended_ms);
        let (missed, _) = self.missed.iter().min().copied()?;
        self.finish_waiting(missed)
    }

    /// Something else was done at `at_ms`, so later frames do not show the result of what is
    /// waiting. It also ends scrolling. A press under way is left alone.
    pub fn next_interaction(&mut self, at_ms: u64) -> Option<Finished> {
        self.end_scroll().or_else(|| self.finish_waiting(at_ms))
    }

    fn finish_waiting(&mut self, at_ms: u64) -> Option<Finished> {
        let mut awaiting = self.awaiting.take()?;
        if let Some(after) = awaiting.after.take() {
            return Some(awaiting.finish(after));
        }
        let settled = awaiting.settled.clone();
        let after = match settled.filter(|frame| frame.taken_until_ms < at_ms) {
            Some(frame) => Chosen::Captured(frame),
            None => match self.latest(&awaiting, at_ms) {
                Some(frame) => Chosen::DidNotSettle(frame),
                None => Chosen::Unavailable(NoImage::NextInteraction),
            },
        };
        Some(awaiting.finish(after))
    }

    /// Interactions may have been missed between these times.
    pub fn missed(&mut self, from_ms: u64, until_ms: u64) -> Option<Finished> {
        if !self.missed.contains(&(from_ms, until_ms)) {
            self.missed.push((from_ms, until_ms));
        }
        if let Some(ongoing) = &mut self.ongoing {
            ongoing.is_missed |= (from_ms..=until_ms).contains(&ongoing.pressed.at_ms);
        }
        if self
            .awaiting
            .as_ref()
            .is_some_and(|awaiting| until_ms <= awaiting.ended_ms)
        {
            return None;
        }
        self.finish_waiting(from_ms)
    }

    /// Finishes what is waiting, if its result is known by now, and ends scrolling that has
    /// stopped. Call this only if no input is waiting to be reported.
    pub fn settle(&mut self, now_ms: u64) -> Option<Finished> {
        if let Some(Ongoing {
            kind: Kind::Scroll { seen_ms, .. },
            ..
        }) = self.ongoing
            && seen_ms + SCROLL_ENDS + REPORTED <= now_ms
            && let Some(finished) = self.end_scroll()
        {
            return Some(finished);
        }
        let awaiting = self.awaiting.as_ref()?;
        if awaiting.after.is_none() {
            let after = self.result(awaiting, now_ms)?;
            self.awaiting.as_mut()?.after = Some(after);
        }
        let mut awaiting = self
            .awaiting
            .take_if(|awaiting| awaiting.open_until_ms <= now_ms)?;
        let after = awaiting.after.take()?;
        Some(awaiting.finish(after))
    }

    /// The image from after what is waiting, if that is certain by now.
    fn result(&self, awaiting: &Awaiting, now_ms: u64) -> Option<Chosen> {
        let deadline = awaiting.ended_ms + SETTLE;
        if let Some(frame) = &awaiting.settled {
            return (frame.taken_until_ms + REPORTED <= now_ms)
                .then(|| Chosen::Captured(frame.clone()));
        }
        if deadline + REPORTED > now_ms {
            return None;
        }
        Some(match self.latest(awaiting, deadline + 1) {
            Some(frame) => Chosen::DidNotSettle(frame),
            None => Chosen::Unavailable(self.problem.unwrap_or(NoImage::NotInTime)),
        })
    }

    /// Recording broke off at `at_ms`. Forgets every frame, and ends whatever is under way or
    /// waiting, with `reason` in place of its image.
    pub fn end(&mut self, reason: NoImage, at_ms: u64) -> Closed {
        let mut closed = self.cut_off(reason);
        if let Some(ongoing) = self.ongoing.take()
            && let Kind::Scroll { extent, seen_ms } = ongoing.kind
        {
            closed.finished.push(Finished {
                at_ms: ongoing.pressed.at_ms,
                begun: ongoing.begun,
                gesture: Gesture::Scroll {
                    extent,
                    end_ms: seen_ms,
                    is_complete: seen_ms + SCROLL_ENDS <= at_ms,
                },
                before: ongoing.pressed.before,
                after: Chosen::Unavailable(reason),
            });
        }
        if let Some(mut awaiting) = self.awaiting.take() {
            let after = awaiting.after.take();
            let after = after.unwrap_or(Chosen::Unavailable(reason));
            closed.finished.push(awaiting.finish(after));
        }
        *self = Self {
            // They may still be waiting to be saved.
            in_memory: std::mem::take(&mut self.in_memory),
            ..Self::default()
        };
        closed
    }

    /// Ends a press that was not released as far as is known. What was seen of a drag is kept.
    fn cut_off(&mut self, reason: NoImage) -> Closed {
        let press = self
            .ongoing
            .take_if(|ongoing| !matches!(ongoing.kind, Kind::Scroll { .. }));
        let Some(ongoing) = press else {
            return Closed::default();
        };
        let at_ms = ongoing.pressed.at_ms;
        let mut closed = Closed {
            finished: ongoing.first.into_iter().collect(),
            cut_off: None,
        };
        if let Kind::Drag {
            button,
            path,
            seen_ms,
        } = ongoing.kind
        {
            closed.finished.push(Finished {
                at_ms,
                begun: ongoing.begun,
                gesture: Gesture::Drag {
                    button,
                    path,
                    end_ms: seen_ms,
                    is_complete: false,
                },
                before: ongoing.pressed.before,
                after: Chosen::Unavailable(reason),
            });
        } else if !ongoing.is_missed {
            closed.cut_off = Some(at_ms);
        }
        closed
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

impl Awaiting {
    /// Whether a frame shows the window that was used, afterwards and in time.
    fn is_after(&self, frame: &Frame) -> bool {
        frame.shot.scope == self.pressed.scope
            && frame.taken_from_ms > self.ended_ms
            && frame.taken_until_ms <= self.ended_ms + SETTLE
    }

    fn finish(self, after: Chosen) -> Finished {
        Finished {
            at_ms: self.pressed.at_ms,
            begun: self.begun,
            gesture: self.gesture,
            before: self.pressed.before,
            after,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mapping, Point, ScreenPoint, SecureFieldCheck, Shot};

    const WINDOW: Scope = Scope::Window(1);
    const OTHER: Scope = Scope::Window(2);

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
        let mut finished = hold(frames, at, None).finished;
        finished.extend(frames.click(at, released, REPEAT));
        finished
    }

    const REPEAT: u64 = 500;

    /// Presses the main button.
    fn hold(frames: &mut Frames, at: u64, follows: Option<u64>) -> Closed {
        frames.press(at, WINDOW);
        frames.hold(at, Button::Main, begun(1.0), follows)
    }

    fn begun(x: f64) -> Begun {
        let at = Point { x, y: 1.0 };
        Begun {
            window: WindowContext {
                app: "Fixture".into(),
                title: None,
            },
            target: Target::Fallback {
                at,
                secure_field_check: SecureFieldCheck::Unavailable,
            },
            at,
        }
    }

    fn only(mut closed: Closed) -> Finished {
        assert_eq!((closed.finished.len(), closed.cut_off), (1, None));
        closed.finished.remove(0)
    }

    /// The image from before a click at `at`, as what it shows.
    fn before(taken: &[Frame], at: u64) -> Result<u8, NoImage> {
        let mut frames = Frames::default();
        for frame in taken {
            assert!(frames.make_room());
            frames.add(frame.clone());
        }
        assert!(click(&mut frames, at, at).is_empty());
        shown(&only(frames.end(NoImage::Stopped, at)).before)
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
        hold(&mut frames, 1000, None);
        assert_eq!(frames.missed(1300, 1300), None);
        sample(&mut frames, &[(1400, 1), (1900, 1)]);
        let finished = frames.click(1000, 1050, REPEAT).unwrap();
        let after = shown(&finished.after);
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
        assert_eq!(only(frames.end(NoImage::Paused, 1300)).at_ms, 1200);
    }

    #[test]
    fn a_break_drops_every_frame_and_gives_the_reason() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(500, 1)]);
        click(&mut frames, 1000, 1000);
        sample(&mut frames, &[(1500, 2), (2000, 2)]);
        let finished = only(frames.end(NoImage::Paused, 2200));
        assert_eq!(shown(&finished.after), Err(NoImage::Paused));
        assert_eq!(shown(&finished.before), Ok(1));
        assert!(frames.samples.is_empty());
        // Only the one that is evidence is left, until it is saved.
        frames.make_room();
        assert_eq!(frames.in_memory.len(), 1);
        drop(finished);
        frames.make_room();
        assert!(frames.in_memory.is_empty());
        assert_eq!(frames.end(NoImage::Paused, 9000), Closed::default());
    }

    #[test]
    fn a_press_does_not_outlast_a_break() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(500, 1)]);
        frames.press(900, WINDOW);
        assert_eq!(frames.end(NoImage::Paused, 9000), Closed::default());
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
        unsaved.extend(frames.end(NoImage::Paused, 11_300).finished);
        assert_eq!(unsaved.len(), 3);
        assert!(!frames.make_room());
        assert_eq!(frames.problem, Some(NoImage::Busy));
        unsaved.clear();
        assert!(frames.make_room());
    }

    #[test]
    fn two_clicks_that_belong_together_are_one_double_click() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(500, 1)]);
        click(&mut frames, 1000, 1050);
        sample(&mut frames, &[(1060, 2)]);
        // On something else, because the first click changed what is there.
        frames.press(1300, WINDOW);
        let closed = frames.hold(1300, Button::Main, begun(9.0), Some(1000));
        assert_eq!(closed, Closed::default());
        assert_eq!(frames.click(1300, 1350, REPEAT), None);
        sample(&mut frames, &[(1500, 3), (2000, 3)]);
        assert_eq!(frames.settle(2100 + REPORTED - 1), None);
        let finished = frames.settle(2100 + REPORTED).unwrap();
        assert_eq!(finished.gesture, Gesture::DoubleClick);
        assert_eq!((finished.at_ms, &finished.begun), (1000, &begun(1.0)));
        assert_eq!(shown(&finished.before), Ok(1));
        assert_eq!(shown(&finished.after), Ok(3));

        // A third click is one of its own.
        let third = click(&mut frames, 2500, 2550);
        assert!(third.is_empty());
        let finished = only(frames.end(NoImage::Stopped, 2600));
        assert_eq!(finished.gesture, Gesture::Click);
    }

    #[test]
    fn a_click_waits_until_it_cannot_become_a_double_click() {
        // Longer than any image takes.
        let repeat = 5000;
        let mut frames = Frames::default();
        hold(&mut frames, 1000, None);
        frames.click(1000, 1000, repeat);
        sample(&mut frames, &[(1500, 1), (2000, 2), (2500, 3)]);
        for at in 0..10 {
            assert_eq!(frames.settle(3000 + at * 300), None);
            sample(&mut frames, &[(3100 + at * 300, 9)]);
        }
        assert_eq!(frames.settle(6000 + REPORTED - 1), None);
        let finished = frames.settle(6000 + REPORTED).unwrap();
        assert_eq!(finished.gesture, Gesture::Click);
        let Chosen::DidNotSettle(frame) = &finished.after else {
            panic!("{finished:?}");
        };
        assert_eq!(frame.taken_from_ms, 2500);
    }

    #[test]
    fn a_click_and_then_a_drag_are_two_interactions() {
        let mut frames = Frames::default();
        click(&mut frames, 1000, 1050);
        hold(&mut frames, 1300, Some(1000));
        let first = frames.drag(1300, 1400, Point { x: 9.0, y: 1.0 }).unwrap();
        assert_eq!((first.at_ms, first.gesture), (1000, Gesture::Click));
        assert_eq!(frames.end_drag(1300, 1500), None);
        let second = only(frames.end(NoImage::Stopped, 1600));
        assert!(matches!(
            second.gesture,
            Gesture::Drag {
                is_complete: true,
                ..
            }
        ));

        // The same if recording breaks off before that is known.
        let mut frames = Frames::default();
        click(&mut frames, 1000, 1050);
        hold(&mut frames, 1300, Some(1000));
        let closed = frames.end(NoImage::Stopped, 1350);
        assert_eq!(closed.finished[0].gesture, Gesture::Click);
        assert_eq!((closed.finished.len(), closed.cut_off), (1, Some(1300)));
    }

    #[test]
    fn a_drag_has_images_from_before_the_press_and_after_the_release() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(500, 1)]);
        hold(&mut frames, 1000, None);
        // Long enough for every other frame to be from during the drag.
        for at in 1..10 {
            assert_eq!(
                frames.drag(1000, 1000 + at * 500, begun(at as f64 * 10.0).at),
                None
            );
            sample(&mut frames, &[(1000 + at * 500, 7)]);
            assert_eq!(frames.settle(1100 + at * 500), None);
        }
        assert_eq!(frames.end_drag(1000, 6000), None);
        sample(&mut frames, &[(6100, 2), (6600, 2)]);
        let finished = frames.settle(9000).unwrap();
        assert_eq!(shown(&finished.before), Ok(1));
        assert_eq!(shown(&finished.after), Ok(2));
        let Gesture::Drag {
            path,
            end_ms: 6000,
            is_complete: true,
            ..
        } = finished.gesture
        else {
            panic!("{finished:?}");
        };
        assert_eq!((path.start.x, path.end.x), (1.0, 90.0));
    }

    /// Such as a press of the other button, or a stray scroll.
    #[test]
    fn what_was_missed_during_a_gesture_does_not_cost_its_image() {
        let missed_until = |until, is_late: bool| {
            let mut frames = Frames::default();
            hold(&mut frames, 1000, None);
            frames.drag(1000, 1500, Point { x: 50.0, y: 1.0 });
            if !is_late {
                assert_eq!(frames.missed(2000, until), None);
            }
            let mut finished = frames.end_drag(1000, 3000);
            if is_late {
                finished = frames.missed(2000, until);
            }
            sample(&mut frames, &[(3100, 2), (3600, 2)]);
            shown(&finished.or_else(|| frames.settle(5000)).unwrap().after)
        };
        for is_late in [false, true] {
            assert_eq!(missed_until(2000, is_late), Ok(2));
            // Something may have been done after the release as well.
            let none = Err(NoImage::NextInteraction);
            assert_eq!(missed_until(3050, is_late), none);
        }

        let mut frames = Frames::default();
        scroll(&mut frames, &[1000, 1400, 1800]);
        assert_eq!(frames.missed(1500, 1500), None);
        sample(&mut frames, &[(1900, 2), (2400, 2)]);
        assert_eq!(shown(&frames.settle(3000).unwrap().after), Ok(2));
    }

    fn down(distance: u64) -> Extent {
        Extent {
            down: distance,
            ..Extent::default()
        }
    }

    /// Scrolls down from the first of these times to the last.
    fn scroll(frames: &mut Frames, times: &[u64]) -> Closed {
        frames.press(times[0], WINDOW);
        let closed = frames.start_scroll(times[0], begun(1.0));
        for &at in times {
            assert!(frames.scroll(times[0], at, at, down(10)));
        }
        closed
    }

    #[test]
    fn scrolling_is_one_interaction_until_it_stops_for_half_a_second() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(500, 1)]);
        scroll(&mut frames, &[1000, 1200, 1699]);
        assert!(!frames.scroll(1000, 2199, 2199, down(10)), "it is over");
        sample(&mut frames, &[(1690, 5), (1800, 2)]);
        assert_eq!(frames.settle(2300), None);
        sample(&mut frames, &[(2300, 2)]);
        let finished = frames.settle(3000).unwrap();
        assert_eq!(
            finished.gesture,
            Gesture::Scroll {
                extent: down(30),
                end_ms: 1699,
                is_complete: true
            }
        );
        assert_eq!(finished.at_ms, 1000);
        assert_eq!(shown(&finished.before), Ok(1));
        assert_eq!(shown(&finished.after), Ok(2));
    }

    #[test]
    fn a_click_ends_scrolling() {
        let mut frames = Frames::default();
        scroll(&mut frames, &[1000, 1200]);
        sample(&mut frames, &[(1210, 2)]);
        let finished = click(&mut frames, 1400, 1450);
        assert_eq!((finished.len(), finished[0].at_ms), (1, 1000));
        assert!(matches!(finished[0].after, Chosen::DidNotSettle(_)));
        assert!(!frames.scroll(1000, 1500, 1500, down(10)));
    }

    #[test]
    fn a_break_marks_what_was_not_over_as_incomplete() {
        for (at, expected) in [(1699, false), (1700, true)] {
            let mut frames = Frames::default();
            scroll(&mut frames, &[1000, 1200]);
            let finished = only(frames.end(NoImage::Paused, at));
            let Gesture::Scroll { is_complete, .. } = finished.gesture else {
                panic!("{finished:?}");
            };
            assert_eq!(is_complete, expected);
            assert_eq!(shown(&finished.after), Err(NoImage::Paused));
            assert!(!frames.scroll(1000, at + 1, at + 1, down(10)));
        }

        let mut frames = Frames::default();
        hold(&mut frames, 1000, None);
        frames.drag(1000, 1100, Point { x: 50.0, y: 1.0 });
        let finished = only(frames.end(NoImage::Paused, 1500));
        let Gesture::Drag {
            path,
            end_ms: 1100,
            is_complete: false,
            ..
        } = finished.gesture
        else {
            panic!("{finished:?}");
        };
        assert_eq!(path.end.x, 50.0);
        // Nothing that comes later is added.
        assert_eq!(frames.drag(1000, 1600, Point { x: 90.0, y: 1.0 }), None);
        assert_eq!(frames.end_drag(1000, 1600), None);
        assert_eq!(frames.end(NoImage::Paused, 1700), Closed::default());
    }

    #[test]
    fn a_press_whose_release_was_missed_is_not_marked_twice() {
        let mut frames = Frames::default();
        hold(&mut frames, 1000, None);
        frames.missed(1000, 1500);
        assert_eq!(frames.end(NoImage::Paused, 2000), Closed::default());
        hold(&mut frames, 3000, None);
        assert_eq!(hold(&mut frames, 4000, None).cut_off, Some(3000));
    }
}
