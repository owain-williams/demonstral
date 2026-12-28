//! Whether the selected window is safely in use. Reports only the facts that
//! `demonstral-policy` needs, never which other app or window it saw.

use demonstral_policy::{Focus, Surroundings, WindowOwnership};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use objc2_application_services::AXError;
use objc2_core_foundation::CGRect;

use crate::{
    Permission, Window,
    accessibility::{Attribute, Element, Secure},
    is_granted, on_screen_windows,
    windows::{SMALLEST, exists},
};

/// The window level of open menus.
const MENU: i32 = 101;
/// The levels of the Dock and the menu bar, which are always there and belong to no window.
const FURNITURE: [i32; 2] = [20, 24];

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    safe fn IsSecureEventInputEnabled() -> u8;
}

/// Whether any app has turned on the system's secure input mode.
pub fn secure_input() -> bool {
    IsSecureEventInputEnabled() != 0
}

/// Watches over one selected window.
pub struct Guard {
    id: u32,
    pid: i32,
    app: Element,
    /// The window as Accessibility knows it, once identified for certain.
    window: Option<Element>,
}

impl Guard {
    pub fn new(id: u32, pid: i32) -> Self {
        Self {
            id,
            pid,
            app: Element::application(pid),
            window: None,
        }
    }

    /// Checks everything once. Waits for the selected app to answer, so call it away from
    /// the UI thread.
    pub fn surroundings(&mut self) -> Surroundings {
        autoreleasepool(|_| self.check())
    }

    fn check(&mut self) -> Surroundings {
        let windows = on_screen_windows();
        let selected = windows
            .iter()
            .find(|window| (window.id, window.pid) == (self.id, self.pid));
        let mut surroundings = Surroundings {
            has_permissions: Permission::ALL.into_iter().all(is_granted),
            window_exists: selected.is_some() || self.exists_off_screen(),
            active: WindowOwnership::Unknown,
            focus: Focus::Ordinary,
            secure_input: secure_input(),
        };
        if !surroundings.has_permissions || !surroundings.window_exists {
            return surroundings;
        }

        let front = NSWorkspace::sharedWorkspace().frontmostApplication();
        match front.map(|app| app.processIdentifier()) {
            None => return surroundings,
            Some(pid) if pid != self.pid => {
                surroundings.active = WindowOwnership::Unselected;
                return surroundings;
            }
            Some(_) => {}
        }
        let checked = selected
            .map_or(Ok(WindowOwnership::Unknown), |window| {
                self.active(window.frame)
            })
            .and_then(|active| Ok((active, self.focus()?)));
        match checked {
            Ok((active, focus)) => {
                surroundings.active = if active.permits_capture() && is_covered(&windows, self.id) {
                    WindowOwnership::Unknown
                } else {
                    active
                };
                surroundings.focus = focus;
            }
            // The permission check can be slower to notice.
            Err(Refused) => surroundings.has_permissions = false,
        }
        surroundings
    }

    /// The window server keeps some windows after they are closed, and Accessibility knows
    /// better which are gone.
    fn exists_off_screen(&self) -> bool {
        exists(self.id, self.pid) && !self.window.as_ref().is_some_and(is_gone)
    }

    /// Whose window is active within the selected app. `frame` is where the selected window
    /// is now.
    fn active(&mut self, frame: CGRect) -> Result<WindowOwnership, Refused> {
        let focused = match self.app.element(Attribute::FocusedWindow) {
            Ok(focused) => focused,
            Err(AXError::APIDisabled) => return Err(Refused),
            Err(_) => return Ok(WindowOwnership::Unknown),
        };
        if self.window.is_none() {
            self.window = self.app.window_with_frame(frame);
        }
        let Some(window) = &self.window else {
            return Ok(WindowOwnership::Unknown);
        };
        if focused == *window {
            return Ok(WindowOwnership::Selected);
        }
        if is_gone(window) {
            // Identify it again at the next check, since it is still on screen.
            self.window = None;
            return Ok(WindowOwnership::Unknown);
        }
        // A sheet or dialog may belong to the selected window.
        let is_ordinary = focused
            .text(Attribute::Subrole)
            .is_ok_and(|subrole| subrole == "AXStandardWindow");
        Ok(if is_ordinary {
            WindowOwnership::Unselected
        } else {
            WindowOwnership::Unknown
        })
    }

    fn focus(&self) -> Result<Focus, Refused> {
        // The control can disappear between the two questions, so ask once more.
        for _ in 0..2 {
            let focused = self.app.element(Attribute::FocusedElement);
            let focus = focus(focused.map(|focused| focused.secure()))?;
            if focus != Focus::Unknown {
                return Ok(focus);
            }
        }
        Ok(Focus::Unknown)
    }
}

/// macOS refused Accessibility for lack of permission.
#[derive(Debug, PartialEq, Eq)]
struct Refused;

/// What asking an app for its focused control says about focus.
fn focus(focused: Result<Secure, AXError>) -> Result<Focus, Refused> {
    match focused {
        Ok(Secure::Yes) => Ok(Focus::Secure),
        Ok(Secure::No) => Ok(Focus::Ordinary),
        // Nothing has focus.
        Err(AXError::NoValue) => Ok(Focus::Ordinary),
        Err(AXError::APIDisabled) => Err(Refused),
        // Includes an app that never reports focus, where a secure field would go unnoticed.
        Ok(Secure::Unknown) | Err(_) => Ok(Focus::Unknown),
    }
}

fn is_gone(window: &Element) -> bool {
    window.text(Attribute::Role) == Err(AXError::InvalidUIElement)
}

/// Whether any app has a menu open, or a window in front of the selected one, such as a
/// sheet, popup or system dialog. A dialog can take over without its app becoming active,
/// so it does not matter whose it is. Nothing here can tell whether it belongs to the
/// selected window. `windows` is front to back.
fn is_covered(windows: &[Window], id: u32) -> bool {
    let Some(index) = windows.iter().position(|window| window.id == id) else {
        return true;
    };
    let selected = windows[index].frame;
    // The recorder panel is at the level of menus, and stays in front.
    let own = std::process::id() as i32;
    windows[..index].iter().any(|window| {
        // Tooltips and status bars are smaller than any window or list of choices.
        let is_large = window.frame.size.width >= SMALLEST && window.frame.size.height >= SMALLEST;
        window.pid != own
            && window.alpha > 0.0
            && !FURNITURE.contains(&window.layer)
            && (window.layer == MENU || is_large && overlap(window.frame, selected))
    })
}

fn overlap(a: CGRect, b: CGRect) -> bool {
    let apart = |a_start: f64, a_length: f64, b_start: f64, b_length: f64| {
        a_start + a_length <= b_start || b_start + b_length <= a_start
    };
    !apart(a.origin.x, a.size.width, b.origin.x, b.size.width)
        && !apart(a.origin.y, a.size.height, b.origin.y, b.size.height)
}

#[cfg(test)]
mod tests {
    use objc2_core_foundation::{CGPoint, CGSize};

    use super::*;

    const APP: i32 = 7;
    const OTHER: i32 = 8;

    fn window(
        id: u32,
        pid: i32,
        layer: i32,
        (x, y, width, height): (f64, f64, f64, f64),
    ) -> Window {
        Window {
            id,
            pid,
            layer,
            frame: CGRect {
                origin: CGPoint { x, y },
                size: CGSize { width, height },
            },
            alpha: 1.0,
            is_on_screen: true,
            title: None,
        }
    }

    #[test]
    fn a_menu_or_window_in_front_covers_the_window_whoever_owns_it() {
        // On a display left of the main one.
        let selected = window(1, APP, 0, (-900.0, 100.0, 500.0, 400.0));
        let covered = |front: Window| is_covered(&[front, selected.clone()], 1);
        let on_top = (-800.0, 130.0, 300.0, 200.0);

        for pid in [APP, OTHER] {
            // A sheet or dialog, a system dialog, and a menu with one item elsewhere.
            assert!(covered(window(2, pid, 0, on_top)));
            assert!(covered(window(2, pid, 8, on_top)));
            assert!(covered(window(2, pid, MENU, (0.0, 24.0, 120.0, 30.0))));

            // Beside the window, a tooltip on it, and an invisible window.
            assert!(!covered(window(2, pid, 0, (-400.0, 100.0, 300.0, 200.0))));
            assert!(!covered(window(2, pid, 0, (-800.0, 130.0, 200.0, 20.0))));
            let mut invisible = window(2, pid, 0, on_top);
            invisible.alpha = 0.0;
            assert!(!covered(invisible));

            // Behind it.
            let behind = window(2, pid, 0, on_top);
            assert!(!is_covered(&[selected.clone(), behind], 1));
        }
        // Not on screen at all.
        assert!(is_covered(&[], 1));
    }

    #[test]
    fn the_recorder_panel_dock_and_menu_bar_do_not_cover_the_window() {
        let everywhere = (0.0, 0.0, 1920.0, 1080.0);
        let selected = window(1, APP, 0, everywhere);
        let own = std::process::id() as i32;
        for front in [
            window(2, own, MENU, (1500.0, 50.0, 320.0, 360.0)),
            window(2, OTHER, 20, everywhere),
            window(2, OTHER, 24, (0.0, 0.0, 1920.0, 44.0)),
            window(2, OTHER, 25, (1700.0, 0.0, 144.0, 30.0)),
        ] {
            assert!(
                !is_covered(&[front.clone(), selected.clone()], 1),
                "{front:?}"
            );
        }
    }

    #[test]
    fn focus_is_safe_only_if_the_app_can_report_it() {
        for (focused, expected) in [
            (Ok(Secure::Yes), Ok(Focus::Secure)),
            (Ok(Secure::No), Ok(Focus::Ordinary)),
            (Ok(Secure::Unknown), Ok(Focus::Unknown)),
            (Err(AXError::NoValue), Ok(Focus::Ordinary)),
            (Err(AXError::AttributeUnsupported), Ok(Focus::Unknown)),
            (Err(AXError::CannotComplete), Ok(Focus::Unknown)),
            (Err(AXError::APIDisabled), Err(Refused)),
        ] {
            assert_eq!(focus(focused), expected, "{focused:?}");
        }
    }
}
