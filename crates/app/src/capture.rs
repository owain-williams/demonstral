//! Turns what the platform adapter observes into observations of the recording. Runs on the
//! adapter's thread, never in an input callback or on the UI thread.

use std::{sync::Arc, time::Instant};

use demonstral_engine::{Action, Click, Image, IncompleteCause, NoImage, WindowContext};
use demonstral_platform::{Found, Input, Missed};
use demonstral_storage::{LiveRecording, Observation, Refused};
use gpui::BackgroundExecutor;

pub struct Capture {
    live: Arc<LiveRecording>,
    /// The name of the app being recorded.
    app: String,
    executor: BackgroundExecutor,
    /// The click under way and when it began, until the button is released.
    pressed: Option<(Instant, Observation)>,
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
            Input::Down { at, look } => {
                self.pressed = self.down(at, look).map(|click| (at, click));
            }
            Input::Up {
                pressed_at,
                is_click,
            } => {
                if let Some((at, click)) = self.pressed.take_if(|(at, _)| *at == pressed_at)
                    && is_click
                {
                    self.offer(at, click);
                }
            }
            // The click under way is not affected: if its own release is missing, no other
            // release is taken for it, and what was missed includes it.
            Input::Missed(missed) => self.missed(missed),
        }
    }

    fn offer(&self, at: Instant, click: Observation) {
        match self.live.offer(click) {
            // If too much is waiting, that is now what has to be saved.
            Ok(()) | Err(Refused::QueueFull) => self.save(),
            // Recording was paused since the press, so the target is dropped for good.
            Err(Refused::NotRecording) => self.missed_one(at, IncompleteCause::NotInTime),
        }
    }

    fn down(&self, at: Instant, look: &mut dyn FnMut() -> Found) -> Option<Observation> {
        // Before looking: what is clicked during a pause is none of our business.
        let Some((during, at_ms)) = self.live.interval_at(at) else {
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
