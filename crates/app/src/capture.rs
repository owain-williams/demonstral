//! Turns what the platform adapter observes into observations of the recording. Runs on the
//! adapter's thread, never in an input callback or on the UI thread.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use demonstral_engine::{
    Begun, Extent, IncompleteCause, Point, SCROLL_ENDS, Scope, ScreenPoint, WindowContext,
};
use demonstral_platform::{Found, Input, Look, Missed, Place, Release};
use demonstral_storage::{LiveRecording, Press};
use gpui::BackgroundExecutor;

pub struct Capture {
    live: Arc<LiveRecording>,
    /// The name of the app being recorded.
    app: String,
    scope: Scope,
    executor: BackgroundExecutor,
    /// The press under way in the window, until the button is released.
    pressed: Option<Pressed>,
    /// The last scrolling, which may go on.
    scrolled: Option<Scrolled>,
}

/// What an interaction in the window began with.
struct Pressed {
    at: Instant,
    press: Press,
    /// Where the window was.
    origin: ScreenPoint,
}

struct Scrolled {
    place: Place,
    until: Instant,
    found: Scrolling,
}

#[derive(Clone, Copy)]
enum Scrolling {
    Inside(Press),
    Elsewhere,
    /// It could not be checked, and is marked up to this moment.
    Unchecked(Instant),
}

/// How a lookup ended.
enum Looked {
    Inside(Press, Begun, ScreenPoint),
    Elsewhere,
    Unchecked,
    /// Recording is or was paused.
    NotRecording,
}

const STOPPED_SCROLLING: Duration = Duration::from_millis(SCROLL_ENDS);

impl Capture {
    pub fn new(
        live: Arc<LiveRecording>,
        app: String,
        scope: Scope,
        executor: BackgroundExecutor,
    ) -> Self {
        Self {
            live,
            app,
            scope,
            executor,
            pressed: None,
            scrolled: None,
        }
    }

    pub fn receive(&mut self, input: Input) {
        match input {
            Input::Down {
                at,
                point,
                button,
                follows,
                look,
            } => {
                self.pressed = None;
                if let Looked::Inside(press, begun, origin) = self.look(at, point, (at, at), look) {
                    let held = self.live.hold(press, button, begun, follows);
                    // Something before it may be complete now, or this may have to be marked.
                    self.save();
                    self.pressed = held.is_ok().then_some(Pressed { at, press, origin });
                }
            }
            Input::Dragged { pressed_at, at, to } => {
                if let Some(pressed) = self.pressed.as_ref().filter(|p| p.at == pressed_at)
                    && self
                        .live
                        .drag(pressed.press, at, relative(to, pressed.origin))
                {
                    self.save();
                }
            }
            // If recording broke off since the press, none of this has any effect.
            Input::Up {
                pressed_at,
                at,
                release,
            } => {
                let Some(pressed) = self.pressed.take_if(|pressed| pressed.at == pressed_at) else {
                    return;
                };
                let is_finished = match release {
                    Release::Click { repeat } => self.live.click(pressed.press, at, repeat),
                    Release::Drag { to } => {
                        let is_finished =
                            self.live
                                .drag(pressed.press, at, relative(to, pressed.origin));
                        self.live.end_drag(pressed.press, at) || is_finished
                    }
                };
                if is_finished {
                    self.save();
                }
            }
            Input::Scrolled {
                from,
                until,
                place,
                by,
                look,
            } => self.scrolled(from, until, place, by, look),
            // The press under way is not affected: if its own release is missing, no other
            // release is taken for it, and what was missed includes it.
            Input::Missed(missed) => self.missed(missed),
        }
    }

    fn scrolled(&mut self, from: Instant, until: Instant, place: Place, by: Extent, look: Look) {
        let last = self.scrolled.take().filter(|last| {
            last.place == place && from.saturating_duration_since(last.until) < STOPPED_SCROLLING
        });
        let mut unmarked = from;
        let goes_on = match last.map(|last| last.found) {
            None => None,
            Some(Scrolling::Inside(press)) => self
                .live
                .scroll(press, from, until, by)
                .then_some(Scrolling::Inside(press)),
            Some(Scrolling::Elsewhere) => Some(Scrolling::Elsewhere),
            // Asks again now and then, instead of marking every bit of it.
            Some(Scrolling::Unchecked(marked)) => {
                unmarked = marked;
                (until.saturating_duration_since(marked) < STOPPED_SCROLLING)
                    .then_some(Scrolling::Unchecked(marked))
            }
        };
        let found =
            goes_on.or_else(
                || match self.look(from, place.point, (unmarked, until), look) {
                    Looked::Inside(press, begun, _) => {
                        let started = self.live.start_scroll(press, begun);
                        self.save();
                        started.ok()?;
                        self.live.scroll(press, from, until, by);
                        Some(Scrolling::Inside(press))
                    }
                    Looked::Elsewhere => Some(Scrolling::Elsewhere),
                    Looked::Unchecked => Some(Scrolling::Unchecked(until)),
                    Looked::NotRecording => None,
                },
            );
        self.scrolled = found.map(|found| Scrolled {
            place,
            until,
            found,
        });
    }

    /// Finds out what the input at `at` was on, if it may be recorded. If that cannot be told,
    /// `unchecked`, from its start to its end, is marked.
    fn look(
        &self,
        at: Instant,
        point: ScreenPoint,
        unchecked: (Instant, Instant),
        look: Look,
    ) -> Looked {
        // Before looking: what is done during a pause is none of our business.
        let Some(press) = self.live.press(at, self.scope) else {
            // Unless it was done while recording, this marks nothing.
            self.missed(Missed {
                from: at,
                until: at,
                cause: IncompleteCause::NotInTime,
            });
            return Looked::NotRecording;
        };
        let looked = match look() {
            Found::Elsewhere => Looked::Elsewhere,
            Found::Unsafe(surroundings) => {
                // Does not wait for the guard to notice.
                if self.live.check(surroundings, self.executor.now()) {
                    self.save();
                }
                Looked::NotRecording
            }
            Found::Unchecked => {
                self.missed(Missed {
                    from: unchecked.0,
                    until: unchecked.1,
                    cause: IncompleteCause::CheckFailed,
                });
                Looked::Unchecked
            }
            Found::Inside {
                title,
                origin,
                target,
            } => {
                let begun = Begun {
                    window: WindowContext {
                        app: self.app.clone(),
                        title,
                    },
                    target,
                    at: relative(point, origin),
                };
                return Looked::Inside(press, begun, origin);
            }
        };
        self.live.forget_press();
        looked
    }

    fn missed(&self, Missed { from, until, cause }: Missed) {
        if self.live.mark_incomplete(from, until, cause) {
            self.save();
        }
    }

    /// In the background, so that the disk does not hold up the next lookup.
    fn save(&self) {
        let live = self.live.clone();
        self.executor.spawn(async move { live.save() }).detach();
    }
}

/// A place on screen, relative to a window with its top left corner at `origin`.
fn relative(place: ScreenPoint, origin: ScreenPoint) -> Point {
    Point {
        x: place.x - origin.x,
        y: place.y - origin.y,
    }
}
