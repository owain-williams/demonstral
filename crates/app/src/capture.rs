//! Turns what the platform adapter observes into observations of the recording. Runs on the
//! adapter's thread, never in an input callback or on the UI thread.

use std::{sync::Arc, time::Instant};

use demonstral_engine::{IncompleteCause, SelectedWindow, Target};
use demonstral_platform::{Found, Input, Missed};
use demonstral_storage::{LiveRecording, Press, Refused};
use gpui::BackgroundExecutor;

pub struct Capture {
    live: Arc<LiveRecording>,
    executor: BackgroundExecutor,
    /// The click under way, until the button is released.
    pressed: Option<Pressed>,
}

struct Pressed {
    at: Instant,
    press: Press,
    window: SelectedWindow,
    target: Target,
}

impl Capture {
    pub fn new(live: Arc<LiveRecording>, executor: BackgroundExecutor) -> Self {
        Self {
            live,
            executor,
            pressed: None,
        }
    }

    pub fn receive(&mut self, input: Input) {
        match input {
            Input::Down { at, look } => {
                self.pressed = self.down(at, look);
                if self.pressed.is_none() {
                    self.live.forget_press();
                }
            }
            Input::Up {
                pressed_at,
                at,
                is_click,
            } => {
                let pressed = self.pressed.take_if(|pressed| pressed.at == pressed_at);
                match pressed {
                    Some(pressed) if is_click => self.offer(pressed, at),
                    Some(_) => self.live.forget_press(),
                    None => {}
                }
            }
            // The click under way is not affected: if its own release is missing, no other
            // release is taken for it, and what was missed includes it.
            Input::Missed(missed) => self.missed(missed),
        }
    }

    fn offer(&self, pressed: Pressed, released_at: Instant) {
        let Pressed {
            at,
            press,
            window,
            target,
        } = pressed;
        match self.live.offer_click(press, released_at, window, target) {
            // A click before it may be complete now. If too much is waiting, that is what has
            // to be saved.
            Ok(()) | Err(Refused::QueueFull) => self.save(),
            // Recording was paused since the press, so the target is dropped for good.
            Err(Refused::NotRecording) => self.missed_one(at, IncompleteCause::NotInTime),
        }
    }

    fn down(&self, at: Instant, look: &mut dyn FnMut() -> Found) -> Option<Pressed> {
        // Before looking: what is clicked during a pause is none of our business.
        let Some(press) = self.live.press(at) else {
            // Unless it was made while recording, this marks nothing.
            self.missed_one(at, IncompleteCause::NotInTime);
            return None;
        };
        match look() {
            Found::Elsewhere => None,
            Found::Unsafe(surroundings) => {
                // Does not wait for the guard to notice.
                if self.live.check(surroundings, self.executor.now()) {
                    self.save();
                }
                None
            }
            Found::Unchecked => {
                self.missed_one(at, IncompleteCause::CheckFailed);
                None
            }
            Found::Click { window, target } => {
                // Also if this becomes a drag, which changes the window just as well.
                if self.live.pressed_in(press, &window) {
                    self.save();
                }
                Some(Pressed {
                    at,
                    press,
                    window,
                    target,
                })
            }
        }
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
