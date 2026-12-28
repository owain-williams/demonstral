//! Turns what the platform adapter observes into observations of the recording. Runs on the
//! adapter's thread, never in an input callback or on the UI thread.

use std::{sync::Arc, time::Instant};

use demonstral_engine::{Action, Click, Image, IncompleteCause, NoImage, WindowContext};
use demonstral_platform::{Found, Input};
use demonstral_storage::{LiveRecording, Observation, Refused};
use gpui::BackgroundExecutor;

pub struct Capture {
    live: Arc<LiveRecording>,
    /// The name of the app being recorded.
    app: String,
    executor: BackgroundExecutor,
    /// The click under way, until the button is released.
    pressed: Option<Observation>,
}

impl Capture {
    pub fn new(live: Arc<LiveRecording>, app: String, executor: BackgroundExecutor) -> Self {
        Self {
            live,
            app,
            executor,
            pressed: None,
        }
    }

    pub fn receive(&mut self, input: Input) {
        match input {
            Input::Down { at, look } => self.pressed = self.down(at, look),
            Input::Up { is_click } => {
                if let Some(click) = self.pressed.take()
                    && is_click
                    // If recording was paused since the press, this drops it for good. If too
                    // much is waiting, that is now what has to be saved.
                    && self.live.offer(click) != Err(Refused::NotRecording)
                {
                    self.save();
                }
            }
            Input::Missed { from, until, cause } => {
                // Its release may be among what was missed, so it is not known to be a click.
                self.pressed = None;
                self.missed(from, until, cause);
            }
        }
    }

    fn down(&self, at: Instant, look: &mut dyn FnMut() -> Found) -> Option<Observation> {
        // Before looking: what is clicked during a pause is none of our business.
        let (during, at_ms) = self.live.interval_at(at)?;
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
                self.missed(at, at, IncompleteCause::CheckFailed);
                None
            }
            Found::Click { title, target } => Some(Observation {
                during,
                at_ms,
                action: Action::Click(Click {
                    window: WindowContext {
                        app: self.app.clone(),
                        title,
                    },
                    target,
                    before: Image::Unavailable(NoImage::NotSupported),
                    after: Image::Unavailable(NoImage::NotSupported),
                }),
                images: Vec::new(),
            }),
        }
    }

    fn missed(&self, from: Instant, until: Instant, cause: IncompleteCause) {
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
