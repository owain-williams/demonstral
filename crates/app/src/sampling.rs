//! Takes screenshots of the chosen window that is active, about twice a second while recording. They stay in
//! memory, in the recording, which saves only those that belong to a click.

use std::{sync::Arc, time::Duration};

use demonstral_engine::NoImage;
use demonstral_platform::NoShot;
use demonstral_policy::Surroundings;
use demonstral_storage::LiveRecording;
use gpui::{App, AppContext, Task};

use crate::system::Camera;

/// From the start of one screenshot to the start of the next.
const PERIOD: Duration = Duration::from_millis(500);
/// How often to see whether a screenshot is due, or a click has its evidence.
const TICK: Duration = Duration::from_millis(100);

/// Runs in the background until the recording ends. Takes nothing while it is paused or
/// suspended.
pub fn sample(live: Arc<LiveRecording>, mut camera: Camera, cx: &App) -> Task<()> {
    let executor = cx.background_executor().clone();
    cx.background_spawn(async move {
        let save = || {
            let live = live.clone();
            executor.spawn(async move { live.save() }).detach();
        };
        let mut due = executor.now();
        while live.status(executor.now()).state.is_active() {
            let now = executor.now();
            if now >= due
                && let Some(sample) = live.start_sample(now)
            {
                due = now + PERIOD;
                let shot = (camera.take)(sample.window());
                let taken = executor.now();
                // The guard may not have noticed yet that something private is on screen.
                let (surroundings, active) = match shot {
                    Err(NoShot::Refused) => (
                        Surroundings {
                            has_permissions: false,
                            ..Surroundings::SAFE
                        },
                        None,
                    ),
                    _ => {
                        let moment = (camera.check)();
                        (moment.surroundings, moment.window)
                    }
                };
                if surroundings.risk().is_some() {
                    if live.check(surroundings, executor.now()) {
                        save();
                    }
                } else if active.is_some_and(|window| window.id == sample.window()) {
                    // Otherwise the user went to another window meanwhile, and it is not known
                    // whether this one was still safe.
                    let shot = shot.map_err(|problem| match problem {
                        NoShot::SystemTooOld => NoImage::SystemTooOld,
                        NoShot::Refused | NoShot::Failed(_) => NoImage::Failed,
                    });
                    live.finish_sample(sample, shot, taken);
                }
            }
            // Read before asking, so that a press reported in between is not overlooked.
            let now = executor.now();
            if (camera.waiting)().is_none() && live.settle(now) {
                save();
            }
            executor.timer(TICK).await;
        }
    })
}
