//! Looks at what surrounds a selected window: whether it still exists and is the active
//! one, and whether anything secret is being typed. Reads no pixels, observes no input, and
//! asks nothing of any app but the selected window's.

use demonstral_policy::{SecureFocus, Surroundings, WindowOwnership};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use objc2_application_services::AXError;
use objc2_core_graphics::{CGWindowLevelForKey, CGWindowLevelKey};

use crate::{
    AppWindow, Permission, Window,
    accessibility::{Attribute, Element},
    is_granted,
    windows::all_windows,
};

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    safe fn IsSecureEventInputEnabled() -> u8;
}

/// Whether some app has asked macOS to protect what is typed, as password prompts do.
pub fn secure_input() -> bool {
    IsSecureEventInputEnabled() != 0
}

/// Watches over one selected window.
pub struct Watcher {
    id: u32,
    pid: i32,
    application: Element,
    /// The selected window as Accessibility knows it, once identified for certain. There is
    /// no public way to get it from the ID.
    window: Option<Element>,
}

// SAFETY: accessibility elements are immutable references to objects in another process,
// with atomic reference counts. The calls are not tied to a thread, and `look` takes
// `&mut self`, so only one thread at a time makes them.
unsafe impl Send for Watcher {}

/// What is known about the selected window itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Presence {
    /// It is there and was identified.
    Identified,
    /// It is there, but not certain to be any window that Accessibility knows.
    Unidentified,
    Closed,
}

impl Watcher {
    /// Makes no call to the other app yet.
    pub fn new(window: &AppWindow) -> Self {
        Self {
            id: window.id,
            pid: window.pid,
            application: Element::application(window.pid),
            window: None,
        }
    }

    /// `None` if macOS does not say which windows there are. Can take a while if the other
    /// app is slow to reply, so call it away from the UI thread.
    pub fn look(&mut self) -> Option<Surroundings> {
        autoreleasepool(|_| self.look_in_pool())
    }

    fn look_in_pool(&mut self) -> Option<Surroundings> {
        let secure_input = secure_input();
        // The permission check can lag behind, so believe the API itself too.
        let has_permissions =
            Permission::ALL.into_iter().all(is_granted) && !self.application.is_refused();
        if !has_permissions {
            return Some(Surroundings {
                has_permissions,
                window_exists: true,
                active_window: WindowOwnership::Unknown,
                secure_focus: SecureFocus::Unknown,
                secure_input,
            });
        }
        let windows = all_windows()?;
        let presence = self.presence(&windows);
        Some(Surroundings {
            has_permissions,
            window_exists: presence != Presence::Closed,
            active_window: self.active_window(&windows, presence),
            // Last, so that a field that opened a menu is noticed along with it.
            secure_focus: secure_focus(self.application.element(Attribute::FocusedElement)),
            secure_input,
        })
    }

    fn presence(&mut self, windows: &[Window]) -> Presence {
        let Some(selected) = windows
            .iter()
            .find(|window| window.id == self.id && window.pid == self.pid)
        else {
            return Presence::Closed;
        };
        // An app can keep a closed window's ID to open it again later. Accessibility then no
        // longer knows the window.
        let is_gone = self
            .window
            .as_ref()
            .is_some_and(|window| window.text(Attribute::Role) == Err(AXError::InvalidUIElement));
        if self.window.is_none() || is_gone {
            let found = is_only_one_there(selected, windows)
                .then(|| self.application.window_with_frame(selected.frame))
                .flatten();
            match found {
                Some(window) => self.window = Some(window),
                None if is_gone && !selected.is_on_screen => return Presence::Closed,
                None => return Presence::Unidentified,
            }
        }
        Presence::Identified
    }

    /// The selected window counts as active only if nothing else of its app might be.
    fn active_window(&self, windows: &[Window], presence: Presence) -> WindowOwnership {
        let front = NSWorkspace::sharedWorkspace().frontmostApplication();
        match front.map(|app| app.processIdentifier()) {
            None => return WindowOwnership::Unknown,
            Some(pid) if pid != self.pid => return WindowOwnership::Unselected,
            Some(_) => {}
        }
        if has_open_menu(self.pid, windows) {
            return WindowOwnership::Unknown;
        }
        let Ok(focused) = self.application.element(Attribute::FocusedWindow) else {
            return WindowOwnership::Unknown;
        };
        if presence == Presence::Identified && self.window.as_ref() == Some(&focused) {
            return WindowOwnership::Selected;
        }
        // A sheet or dialog may belong to the selected window, which nothing confirms yet.
        // Any other standard window certainly does not, provided the selected one is known.
        if presence != Presence::Unidentified
            && focused.text(Attribute::Role).as_deref() == Ok("AXWindow")
            && focused.text(Attribute::Subrole).as_deref() == Ok("AXStandardWindow")
        {
            WindowOwnership::Unselected
        } else {
            WindowOwnership::Unknown
        }
    }
}

/// Whether the window is on screen and no other window of its app is in the same place, so
/// that its position is enough to recognise it.
fn is_only_one_there(selected: &Window, windows: &[Window]) -> bool {
    selected.is_on_screen
        && !windows.iter().any(|window| {
            window.id != selected.id
                && window.pid == selected.pid
                && window.is_on_screen
                && window.alpha > 0.0
                && window.frame == selected.frame
        })
}

/// Menus, pop-up lists and the list of passwords that a secure field offers.
fn has_open_menu(pid: i32, windows: &[Window]) -> bool {
    let menu = CGWindowLevelForKey(CGWindowLevelKey::PopUpMenuWindowLevelKey);
    windows.iter().any(|window| {
        window.pid == pid && window.is_on_screen && window.alpha > 0.0 && window.layer == menu
    })
}

fn secure_focus(focused: Result<Element, AXError>) -> SecureFocus {
    match focused {
        Ok(element) => element.secure(),
        // Nothing has focus, or the app does not say. A click on such a control is flagged
        // for review instead.
        Err(AXError::NoValue | AXError::AttributeUnsupported) => SecureFocus::No,
        Err(_) => SecureFocus::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};

    use super::*;

    fn window(id: u32, layer: i32, x: f64) -> Window {
        Window {
            id,
            pid: 100,
            layer,
            frame: CGRect {
                origin: CGPoint { x, y: 0.0 },
                size: CGSize {
                    width: 400.0,
                    height: 300.0,
                },
            },
            alpha: 1.0,
            is_on_screen: true,
            title: None,
        }
    }

    #[test]
    fn a_window_is_not_recognised_by_position_if_another_is_there_too() {
        let selected = window(1, 0, 0.0);
        let hidden = Window {
            is_on_screen: false,
            ..window(2, 0, 0.0)
        };
        let other_app = Window {
            pid: 200,
            ..window(3, 0, 0.0)
        };
        let fine = [selected.clone(), window(4, 0, 50.0), hidden, other_app];
        assert!(is_only_one_there(&selected, &fine));
        assert!(!is_only_one_there(
            &selected,
            &[selected.clone(), window(2, 0, 0.0)]
        ));
        let minimised = Window {
            is_on_screen: false,
            ..selected
        };
        assert!(!is_only_one_there(&minimised, &[]));
    }

    #[test]
    fn an_open_menu_of_the_same_app_is_noticed() {
        // The layer that `docs/capture-trial.md` found menus at.
        let menu = window(2, 101, 0.0);
        assert!(has_open_menu(100, &[window(1, 0, 0.0), menu.clone()]));
        assert!(!has_open_menu(200, &[menu]));
        assert!(!has_open_menu(100, &[window(1, 0, 0.0), window(3, 3, 0.0)]));
    }

    #[test]
    fn a_failed_focus_check_is_not_taken_for_a_safe_field() {
        assert_eq!(secure_focus(Err(AXError::NoValue)), SecureFocus::No);
        for error in [
            AXError::CannotComplete,
            AXError::APIDisabled,
            AXError::Failure,
        ] {
            assert_eq!(secure_focus(Err(error)), SecureFocus::Unknown);
        }
    }

    /// Runs against live macOS, with or without permissions.
    #[test]
    fn a_window_that_does_not_exist_is_never_safe() {
        let missing = AppWindow {
            id: u32::MAX,
            pid: i32::MAX,
            app: demonstral_policy::App {
                bundle_id: None,
                name: String::new(),
            },
            title: None,
            frame: crate::Frame {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
            is_on_screen: false,
        };
        assert!(demonstral_policy::risk(Watcher::new(&missing).look()).is_some());
    }
}
