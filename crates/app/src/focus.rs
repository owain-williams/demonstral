//! Watches where the keyboard focus goes in the chosen windows while recording, to know where text
//! may be entered. What is typed is never observed.

use std::{sync::Arc, time::Duration};

use demonstral_engine::{FocusedControl, PauseReason, SessionState, SuspendReason};
use demonstral_platform::Focused;
use demonstral_storage::{FocusChange, LiveRecording};
use gpui::{App, AppContext, Task};

use crate::{scope::Windows, system::FocusWatch};

/// The pause between two looks.
const LOOK: Duration = Duration::from_millis(100);

/// Runs in the background until the recording ends. Looks at nothing while it is paused or
/// suspended.
pub fn watch_focus(
    live: Arc<LiveRecording>,
    windows: Windows,
    mut watch: FocusWatch,
    cx: &App,
) -> Task<()> {
    let executor = cx.background_executor().clone();
    cx.background_spawn(async move {
        let save = || {
            let live = live.clone();
            executor.spawn(async move { live.save() }).detach();
        };
        // The stretch of recording of the last look that worked, and when that was.
        let mut last = None;
        loop {
            executor.timer(LOOK).await;
            let now = executor.now();
            let state = live.status(now).state;
            if !state.is_active() {
                return;
            }
            let Some(during) = live.interval() else {
                if matches!(
                    state,
                    SessionState::Paused(PauseReason::Suspended(
                        SuspendReason::SecureField | SuspendReason::SecureInput
                    ))
                ) {
                    // The focus left the field it was in, so going back there is a new visit.
                    watch.focus.forget();
                }
                continue;
            };
            // A press that moved the focus has to be known first.
            if (watch.waiting)().is_some() {
                continue;
            }
            let focused = watch.focus.look();
            let has_marked = if matches!(focused, Focused::Unchecked) {
                live.focus_unchecked(during, now, executor.now())
            } else {
                live.focus_checked(during, now)
            };
            if has_marked {
                save();
            }
            match focused {
                Focused::Unchanged | Focused::Nowhere => last = Some((during, now)),
                Focused::Unsafe(surroundings) => {
                    // Does not wait for the guard to notice.
                    if live.check(surroundings, executor.now()) {
                        save();
                    }
                }
                Focused::Unchecked => {}
                Focused::Moved {
                    at,
                    window,
                    title,
                    target,
                    is_text_entry,
                    is_arrival,
                } => {
                    let Some(window) = windows.context(window, title) else {
                        debug_assert!(false, "only chosen windows are looked at");
                        continue;
                    };
                    if (watch.waiting)().is_some_and(|pressed| pressed <= at) {
                        watch.focus.forget();
                        continue;
                    }
                    let before = last.filter(|(stretch, _)| *stretch == during && !is_arrival);
                    last = Some((during, now));
                    if before.is_none() && !is_text_entry {
                        // It was there when this stretch of recording began, or when the user
                        // came to this window. That is worth
                        // knowing only where text can be entered.
                        continue;
                    }
                    let offered = live.offer_focus(FocusChange {
                        during,
                        from: before.map_or(at, |(_, seen)| seen),
                        at,
                        control: FocusedControl { window, target },
                        is_text_entry,
                    });
                    match offered {
                        Ok(true) => save(),
                        Ok(false) => {}
                        Err(_) => {
                            // Reported again as soon as it can be kept.
                            watch.focus.forget();
                            save();
                        }
                    }
                }
            }
        }
    })
}
