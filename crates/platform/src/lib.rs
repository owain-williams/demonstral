//! Platform adapter: the only crate allowed to contain macOS capture code.
//!
//! Clicks, scrolls and drags are observed only by an [`Observer`], and pixels are read only by a [`Camera`]. The
//! app creates both when the user starts recording. Everything else here does neither: the
//! setup screen reads permission status and the window list and draws an outline, and the
//! guard reports whether one of the selected windows is safely in use. A [`Shortcut`] hears of
//! a single key combination.

pub mod accessibility;
mod guard;
mod motion;
mod mouse;
mod outline;
mod panel;
mod permissions;
mod reveal;
mod screenshot;
mod shortcut;
mod windows;

pub use guard::{ActiveWindow, Checked, Focused, Found, Guard, Selection, secure_input};
pub use motion::reduces_motion;
pub use mouse::{Handler, Input, Missed, Observer};
pub use outline::Outline;
pub use panel::leave_panel;
pub use permissions::{Permission, is_granted, request};
pub use reveal::reveal;
pub use screenshot::{Camera, NoShot};
pub use shortcut::{HotKey, Shortcut};
pub use windows::{AppWindow, Frame, Window, app_windows, on_screen_windows};

/// Whether this build can capture what the user does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureSupport {
    /// Clicks, scrolls and drags with screenshots, and where the keyboard focus goes.
    PointerAndFocus,
}

pub fn capture_support() -> CaptureSupport {
    CaptureSupport::PointerAndFocus
}

#[cfg(test)]
mod tests {
    use std::{ptr, thread, time::Duration};

    use objc2_core_graphics::{CGError, CGEventTapInformation, CGGetEventTapList};

    use super::*;

    /// How many event taps this process has, whatever created them.
    fn own_event_taps() -> usize {
        let mut count = 0;
        // SAFETY: a null list only asks for the number of taps.
        let status = unsafe { CGGetEventTapList(0, ptr::null_mut(), &mut count) };
        assert_eq!(status, CGError::Success);
        let mut taps = Vec::<CGEventTapInformation>::with_capacity(count as usize);
        // SAFETY: the list has room for `count` entries, and the call says how many it filled.
        unsafe {
            let status = CGGetEventTapList(count, taps.as_mut_ptr(), &mut count);
            assert_eq!(status, CGError::Success);
            taps.set_len((count as usize).min(taps.capacity()));
        }
        let own = std::process::id() as i32;
        taps.iter().filter(|tap| tap.tappingProcess == own).count()
    }

    /// One test, because all of a process's taps count.
    #[test]
    fn only_an_observer_observes_input_and_only_until_it_is_dropped() {
        for permission in Permission::ALL {
            is_granted(permission);
        }
        app_windows();
        // This process has no windows at all.
        let selection = || Selection::new([(1, std::process::id() as i32)]);
        assert!(!Guard::new(selection()).check().surroundings.window_exists);
        assert_eq!(own_event_taps(), 0);

        let observer = Observer::start(selection(), Box::new(|_| {}));
        let is_working = observer.status();
        thread::sleep(Duration::from_millis(300));
        // Without permission, macOS makes only a disabled tap, which is given up.
        assert_eq!(is_working(), own_event_taps() > 0);
        drop(observer);
        thread::sleep(Duration::from_millis(500));
        assert_eq!(own_event_taps(), 0);
    }
}
