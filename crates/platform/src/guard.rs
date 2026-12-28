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
                surroundings.active =
                    if active.permits_capture() && is_covered(&windows, self.id, self.pid) {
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
            let focus = match self.app.element(Attribute::FocusedElement) {
                Ok(focused) => match focused.secure() {
                    Secure::Yes => Focus::Secure,
                    Secure::No => Focus::Ordinary,
                    Secure::Unknown => Focus::Unknown,
                },
                Err(AXError::NoValue | AXError::AttributeUnsupported) => Focus::Ordinary,
                Err(AXError::APIDisabled) => return Err(Refused),
                Err(_) => Focus::Unknown,
            };
            if focus != Focus::Unknown {
                return Ok(focus);
            }
        }
        Ok(Focus::Unknown)
    }
}

/// macOS refused Accessibility for lack of permission.
struct Refused;

fn is_gone(window: &Element) -> bool {
    window.text(Attribute::Role) == Err(AXError::InvalidUIElement)
}

/// Whether the app has a menu open, or a window in front of the selected one, such as a
/// sheet or popup. Nothing here can tell whether that belongs to the selected window.
/// `windows` is front to back.
fn is_covered(windows: &[Window], id: u32, pid: i32) -> bool {
    let Some(index) = windows.iter().position(|window| window.id == id) else {
        return true;
    };
    let selected = windows[index].frame;
    windows[..index].iter().any(|window| {
        // Tooltips and status bars are smaller than any window or list of choices.
        let is_large = window.frame.size.width >= SMALLEST && window.frame.size.height >= SMALLEST;
        window.pid == pid
            && window.alpha > 0.0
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
    fn a_menu_sheet_or_popup_of_the_app_covers_the_window() {
        // On a display left of the main one.
        let selected = window(1, APP, 0, (-900.0, 100.0, 500.0, 400.0));
        let covered = |front: Window| is_covered(&[front, selected.clone()], 1, APP);

        // A sheet, and a menu with one item in the menu bar.
        assert!(covered(window(2, APP, 0, (-800.0, 130.0, 300.0, 200.0))));
        assert!(covered(window(2, APP, MENU, (0.0, 24.0, 120.0, 30.0))));

        // Beside the window, a tooltip on it, another app's window, and an invisible one.
        assert!(!covered(window(2, APP, 0, (-400.0, 100.0, 300.0, 200.0))));
        assert!(!covered(window(2, APP, 0, (-800.0, 130.0, 200.0, 20.0))));
        assert!(!covered(window(2, 8, 0, (-800.0, 130.0, 300.0, 200.0))));
        let mut invisible = window(2, APP, 0, (-800.0, 130.0, 300.0, 200.0));
        invisible.alpha = 0.0;
        assert!(!covered(invisible));

        // Behind it.
        let behind = window(2, APP, 0, (-800.0, 130.0, 300.0, 200.0));
        assert!(!is_covered(&[selected.clone(), behind], 1, APP));
        // Not on screen at all.
        assert!(is_covered(&[], 1, APP));
    }
}
