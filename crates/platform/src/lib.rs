//! Platform adapter: the only crate allowed to contain macOS capture code.
//!
//! No capture is implemented yet, so a recording keeps only its timing. The adapter says
//! so explicitly, so that the app never implies otherwise. What is here serves the setup
//! screen, which reads permission status and the window list and draws an outline, and the
//! guard that suspends a recording when its window is not safely in use. None of it observes
//! input or reads a window's pixels.

pub mod accessibility;
mod outline;
mod permissions;
mod watcher;
mod windows;

pub use outline::Outline;
pub use permissions::{Permission, is_granted, request};
pub use watcher::{Watcher, secure_input};
pub use windows::{AppWindow, Frame, Window, app_windows, on_screen_windows};

/// Whether this build can capture what the user does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureSupport {
    /// This build contains no capture code.
    NotImplemented,
}

pub fn capture_support() -> CaptureSupport {
    CaptureSupport::NotImplemented
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path, ptr, sync::atomic::AtomicBool};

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

    #[test]
    fn what_setup_and_the_guard_read_starts_no_input_observer() {
        for permission in Permission::ALL {
            is_granted(permission);
        }
        for window in app_windows().iter().take(1) {
            Watcher::new(window).look(&AtomicBool::new(false));
        }
        assert_eq!(own_event_taps(), 0);
    }

    /// Recording has to add some of these. When it does, replace this test with one that
    /// shows they are used only after Start.
    #[test]
    fn no_source_can_observe_input_or_capture_pixels() {
        const CAPTURE: [&str; 9] = [
            "tap_create",
            "EventTapCreate",
            "addGlobalMonitor",
            "addLocalMonitor",
            "AXObserver",
            "screen_capture_kit",
            "ScreenCaptureKit",
            "WindowListCreateImage",
            "DisplayCreateImage",
        ];
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut checked = 0;
        for source in ["platform/src", "app/src"] {
            for file in fs::read_dir(crates.join(source)).unwrap() {
                let path = file.unwrap().path();
                // This file names them, above.
                if path.extension() != Some("rs".as_ref()) || path.ends_with("platform/src/lib.rs")
                {
                    continue;
                }
                let text = fs::read_to_string(&path).unwrap();
                for name in CAPTURE {
                    assert!(!text.contains(name), "{} uses {name}", path.display());
                }
                checked += 1;
            }
        }
        assert!(checked > 5);
    }
}
