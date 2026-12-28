//! Which of the sampled frames show the moments before and after a click.
//!
//! Frames are only ever in memory here. One is handed out for saving only as the evidence of
//! a click; the others are dropped.
//!
//! Times are milliseconds since the recording started. When a frame was taken is known only
//! as a range, so each rule uses the end of the range that could break it. Two things in the
//! same millisecond have no known order, and then the frame does not count.

use std::{
    collections::VecDeque,
    sync::{Arc, Weak},
};

use crate::{Frame, NoImage, Scope, Target, WindowContext};

/// Most frames in memory at once, including one being taken and those not saved yet.
pub const MOST_FRAMES: usize = 3;
/// How old an image from before an interaction may be.
const BEFORE: u64 = 1000;
/// How long an interaction may take to show its result.
const SETTLE: u64 = 2000;
/// How long after a frame it is certain that a click made before it has been reported, unless
/// it is known to be waiting. Covers the time until a failing observer is noticed.
pub const REPORTED: u64 = 250;

/// Evidence chosen for a click, with pixels that are still to be saved.
#[derive(Clone, Debug, PartialEq)]
pub enum Chosen {
    Captured(Arc<Frame>),
    DidNotSettle(Arc<Frame>),
    Unavailable(NoImage),
}

/// A click whose evidence is complete.
#[derive(Clone, Debug, PartialEq)]
pub struct FinishedClick {
    pub at_ms: u64,
    pub window: WindowContext,
    pub target: Target,
    pub before: Chosen,
    pub after: Chosen,
}

/// The button is down.
struct Pressed {
    at_ms: u64,
    /// The last frame of each window that counts as from before. Which window was pressed is
    /// only known later.
    before: Vec<Arc<Frame>>,
    /// Why there is no such frame, if there is none.
    otherwise: NoImage,
}

/// A click that has no image from after it yet.
struct Awaiting {
    at_ms: u64,
    scope: Scope,
    before: Chosen,
    released_ms: u64,
    window: WindowContext,
    target: Target,
    /// The first frame that was the same as the one before it, both after the click.
    settled: Option<Arc<Frame>>,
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

    /// The button was pressed. Keeps the last frame of each window from before that.
    pub fn press(&mut self, at_ms: u64) {
        let mut before: Vec<Arc<Frame>> = Vec::new();
        for frame in self.samples.iter().rev() {
            let counts = frame.taken_until_ms < at_ms && at_ms - frame.taken_from_ms <= BEFORE;
            if counts
                && before
                    .iter()
                    .all(|kept| kept.shot.scope != frame.shot.scope)
            {
                before.push(frame.clone());
            }
        }
        self.pressed = Some(Pressed {
            at_ms,
            before,
            otherwise: self.problem.unwrap_or(NoImage::NotInTime),
        });
    }

    /// The press was in this window, so frames of any other are not from before it.
    pub fn pressed_in(&mut self, scope: Scope) {
        if let Some(pressed) = &mut self.pressed {
            pressed.before.retain(|frame| frame.shot.scope == scope);
        }
    }

    /// When the button was pressed, if it is not known yet what became of that.
    pub fn pressed_at(&self) -> Option<u64> {
        self.pressed.as_ref().map(|pressed| pressed.at_ms)
    }

    /// The press turned out not to be a click that is recorded.
    pub fn forget_press(&mut self) {
        self.pressed = None;
    }

    /// The press at `at_ms` was a click in the window `scope`. Returns clicks that are finished, in order: one that
    /// was still waiting, and this one if something else is known to have followed it.
    pub fn click(
        &mut self,
        at_ms: u64,
        released_ms: u64,
        scope: Scope,
        window: WindowContext,
        target: Target,
    ) -> Vec<FinishedClick> {
        let mut finished = Vec::new();
        finished.extend(self.next_interaction(at_ms));
        let Some(pressed) = self.pressed.take_if(|pressed| pressed.at_ms == at_ms) else {
            debug_assert!(false, "a click without its press");
            return finished;
        };
        let mut before = pressed.before.into_iter();
        let before = before.find(|frame| frame.shot.scope == scope);
        self.awaiting = Some(Awaiting {
            at_ms,
            scope,
            before: before.map_or(Chosen::Unavailable(pressed.otherwise), Chosen::Captured),
            released_ms,
            window,
            target,
            settled: None,
        });
        self.look_for_settled();
        self.missed.retain(|missed| *missed > at_ms);
        if let Some(missed) = self.missed.iter().min().copied() {
            finished.extend(self.next_interaction(missed));
        }
        finished
    }

    /// Something else was done at `at_ms`, so later frames do not show the result of the click
    /// that is waiting.
    pub fn next_interaction(&mut self, at_ms: u64) -> Option<FinishedClick> {
        let awaiting = self.awaiting.take()?;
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

    /// Interactions may have been missed from `from_ms` on.
    pub fn missed(&mut self, from_ms: u64) -> Option<FinishedClick> {
        if !self.missed.contains(&from_ms) {
            self.missed.push(from_ms);
        }
        self.next_interaction(from_ms)
    }

    /// Finishes the click that is waiting, if its result is known by now. Call this only if no
    /// press is waiting to be reported.
    pub fn settle(&mut self, now_ms: u64) -> Option<FinishedClick> {
        let awaiting = self.awaiting.as_ref()?;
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

    /// Recording broke off. Forgets every frame, and finishes the click that is waiting with
    /// `reason` in place of its image.
    pub fn end(&mut self, reason: NoImage) -> Option<FinishedClick> {
        let awaiting = self.awaiting.take();
        *self = Self {
            // They may still be waiting to be saved.
            in_memory: std::mem::take(&mut self.in_memory),
            ..Self::default()
        };
        Some(awaiting?.finish(Chosen::Unavailable(reason)))
    }

    /// The last frame from after a click, and before `end_ms`.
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
    /// Whether a frame shows the window clicked, after the click and in time.
    fn is_after(&self, frame: &Frame) -> bool {
        frame.shot.scope == self.scope
            && frame.taken_from_ms > self.released_ms
            && frame.taken_until_ms <= self.released_ms + SETTLE
    }

    fn finish(self, after: Chosen) -> FinishedClick {
        FinishedClick {
            at_ms: self.at_ms,
            window: self.window,
            target: self.target,
            before: self.before,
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

    fn click(frames: &mut Frames, at: u64, released: u64) -> Vec<FinishedClick> {
        frames.press(at);
        frames.pressed_in(WINDOW);
        frames.click(at, released, WINDOW, window(), target())
    }

    fn window() -> WindowContext {
        WindowContext {
            app: "Fixture".into(),
            title: None,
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
        shown(&frames.end(NoImage::Stopped).unwrap().before)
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
    fn a_press_keeps_the_last_frame_of_whichever_window_it_was_in() {
        let taken = [
            frame(WINDOW, 100, 200, 1),
            frame(WINDOW, 300, 400, 2),
            frame(OTHER, 500, 600, 3),
        ];
        for (scope, expected) in [(WINDOW, 2), (OTHER, 3)] {
            let mut frames = Frames::default();
            for frame in &taken {
                assert!(frames.make_room());
                frames.add(frame.clone());
            }
            frames.press(700);
            frames.pressed_in(scope);
            // The other window's frame is not held on to.
            assert_eq!(frames.pressed.as_ref().unwrap().before.len(), 1);
            frames.click(700, 700, scope, window(), target());
            let before = frames.end(NoImage::Stopped).unwrap().before;
            assert_eq!(shown(&before), Ok(expected));
        }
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
        frames.press(1000);
        assert_eq!(frames.missed(1300), None);
        sample(&mut frames, &[(1400, 1), (1900, 1)]);
        let finished = frames.click(1000, 1050, WINDOW, window(), target());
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
        assert_eq!(frames.end(NoImage::Paused).unwrap().at_ms, 1200);
    }

    #[test]
    fn a_break_drops_every_frame_and_gives_the_reason() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(500, 1)]);
        click(&mut frames, 1000, 1000);
        sample(&mut frames, &[(1500, 2), (2000, 2)]);
        let finished = frames.end(NoImage::Paused).unwrap();
        assert_eq!(shown(&finished.after), Err(NoImage::Paused));
        assert_eq!(shown(&finished.before), Ok(1));
        assert!(frames.samples.is_empty());
        // Only the one that is evidence is left, until it is saved.
        frames.make_room();
        assert_eq!(frames.in_memory.len(), 1);
        drop(finished);
        frames.make_room();
        assert!(frames.in_memory.is_empty());
        assert_eq!(frames.end(NoImage::Paused), None);
    }

    #[test]
    fn a_press_does_not_outlast_a_break() {
        let mut frames = Frames::default();
        sample(&mut frames, &[(500, 1)]);
        frames.press(900);
        assert_eq!(frames.end(NoImage::Paused), None);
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
        unsaved.extend(frames.end(NoImage::Paused));
        assert_eq!(unsaved.len(), 3);
        assert!(!frames.make_room());
        assert_eq!(frames.problem, Some(NoImage::Busy));
        unsaved.clear();
        assert!(frames.make_room());
    }
}
