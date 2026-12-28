//! Turns what the platform adapter observes into observations of the recording. Runs on the
//! adapter's thread, never in an input callback or on the UI thread.

use std::{sync::Arc, time::Instant};

use demonstral_engine::{
    Button, Extent, Held, IncompleteCause, Place, Scope, ScreenPoint, Target, WindowContext,
};
use demonstral_platform::{Found, Input, Missed};
use demonstral_storage::{LiveRecording, Press, Refused};
use gpui::BackgroundExecutor;

use crate::scope::Windows;

pub struct Capture {
    live: Arc<LiveRecording>,
    windows: Windows,
    executor: BackgroundExecutor,
    /// The press under way, until the button is released.
    pressed: Option<Pressed>,
    /// The last scroll was looked at and is not recorded. Neither is the rest of it.
    ignores_scroll: bool,
}

struct Pressed {
    at: Instant,
    press: Press,
    place: Place,
}

/// What was found in one of the chosen windows.
struct Inside {
    scope: Scope,
    window: WindowContext,
    target: Target,
    place: Place,
}

type Look<'a> = &'a mut dyn FnMut() -> Found;

impl Capture {
    pub fn new(live: Arc<LiveRecording>, windows: Windows, executor: BackgroundExecutor) -> Self {
        Self {
            live,
            windows,
            executor,
            pressed: None,
            ignores_scroll: false,
        }
    }

    pub fn receive(&mut self, input: Input) {
        match input {
            Input::Down {
                at,
                point,
                button,
                is_second,
                look,
            } => self.pressed = self.down(at, point, button, is_second, look),
            Input::Dragged {
                pressed_at,
                at,
                point,
            } => {
                let pressed = self.pressed.as_ref();
                if let Some(pressed) = pressed.filter(|pressed| pressed.at == pressed_at)
                    && self
                        .live
                        .drag_to(pressed.press, at, pressed.place.locate(point))
                {
                    self.save();
                }
            }
            Input::Up {
                pressed_at,
                at,
                open_until,
            } => {
                let pressed = self.pressed.take_if(|pressed| pressed.at == pressed_at);
                if let Some(Pressed { press, .. }) = pressed {
                    match self.live.release(press, at, open_until) {
                        // Something before it may be complete now. If too much is waiting, that
                        // is what has to be saved.
                        Ok(()) | Err(Refused::QueueFull) => self.save(),
                        // What was known by the time recording broke off is kept or marked.
                        Err(Refused::NotRecording) => {}
                    }
                }
            }
            Input::Scrolled {
                from,
                until,
                extent,
                is_new,
                look,
            } => {
                if is_new || !self.live.scroll_on(from, until, extent) {
                    self.ignores_scroll &= !is_new;
                    if !self.ignores_scroll {
                        self.scroll(from, until, extent, look);
                    }
                }
            }
            // The press under way is not affected: if its own release is missing, no other
            // release is taken for it, and what was missed includes it.
            Input::Missed(missed) => self.missed(missed),
        }
    }

    fn down(
        &self,
        at: Instant,
        point: ScreenPoint,
        button: Button,
        is_second: bool,
        look: Look,
    ) -> Option<Pressed> {
        // Before looking: what is clicked during a pause is none of our business.
        let Some(press) = self.live.press(at) else {
            // Unless it was made while recording, this marks nothing.
            self.missed_one(at, IncompleteCause::NotInTime);
            return None;
        };
        let Inside {
            scope,
            window,
            target,
            place,
        } = self.look(at, look)?;
        if !self.enter(press, at, &window) {
            return None;
        }
        let held = Held {
            scope,
            button,
            is_second,
            window,
            target,
            start: place.relative(point),
        };
        match self.live.hold(press, held) {
            Ok(has_finished) => {
                if has_finished {
                    self.save();
                }
                Some(Pressed { at, press, place })
            }
            // Recording was paused since the press, so the target is dropped for good.
            Err(_) => {
                self.missed_one(at, IncompleteCause::NotInTime);
                None
            }
        }
    }

    /// A scroll begins, or goes on after recording broke off.
    fn scroll(&mut self, from: Instant, until: Instant, extent: Extent, look: Look) {
        let Some(press) = self.live.press_to_scroll(from) else {
            self.missed_one(from, IncompleteCause::NotInTime);
            return;
        };
        let Some(Inside {
            scope,
            window,
            target,
            ..
        }) = self.look(from, look)
        else {
            // If recording was suspended, the rest is not looked at anyway.
            self.ignores_scroll = self.live.interval().is_some();
            return;
        };
        if !self.enter(press, from, &window) {
            return;
        }
        let scrolled = self
            .live
            .scroll(press, until, extent, scope, window, target);
        match scrolled {
            Ok(()) | Err(Refused::QueueFull) => self.save(),
            Err(Refused::NotRecording) => self.missed_one(from, IncompleteCause::NotInTime),
        }
    }

    /// If the press or scroll at `at` was in another window than the last one, records that first.
    /// Returns whether recording still goes on.
    fn enter(&self, press: Press, at: Instant, window: &WindowContext) -> bool {
        match self.live.enter_by_press(press, window, self.executor.now()) {
            Ok(has_entered) => {
                if has_entered {
                    self.save();
                }
                true
            }
            Err(refused) => {
                self.live.forget_press();
                if refused == Refused::NotRecording {
                    self.missed_one(at, IncompleteCause::NotInTime);
                }
                // If too much is waiting, that is marked already.
                self.save();
                false
            }
        }
    }

    /// Looks at what was used at `at`. If that may not be recorded, it is forgotten.
    fn look(&self, at: Instant, look: Look) -> Option<Inside> {
        match look() {
            Found::Inside {
                window: id,
                title,
                target,
                place,
            } => match self.windows.context(id, title) {
                Some(window) => {
                    return Some(Inside {
                        scope: Scope::Window(id),
                        window,
                        target,
                        place,
                    });
                }
                None => debug_assert!(false, "only chosen windows are looked at"),
            },
            Found::Elsewhere => {}
            Found::Unsafe(surroundings) => {
                // Does not wait for the guard to notice.
                if self.live.check(surroundings, self.executor.now()) {
                    self.save();
                }
            }
            Found::Unchecked => self.missed_one(at, IncompleteCause::CheckFailed),
        }
        if self.live.forget_press() {
            self.save();
        }
        None
    }

    fn missed_one(&self, at: Instant, cause: IncompleteCause) {
        self.missed(Missed {
            from: at,
            until: at,
            cause,
        });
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
