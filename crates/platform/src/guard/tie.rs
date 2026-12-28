//! Which menus, sheets and dialogs belong to the selected window.
//!
//! The window list cannot tell, so this follows an element inside one of them up to the
//! selected window. Only roles, positions and process IDs are read on the way. Whatever cannot
//! be shown to belong to the window does not.

use objc2_application_services::AXError;
use objc2_core_foundation::{CGPoint, CGRect};

use super::{FURNITURE, Source, Watch, look::contains};
use crate::Window;

/// Most steps from a control up to its window. Web pages nest deeply.
const MAX_ANCESTORS: usize = 100;
/// The elements that have a window of their own. `AXWindow` is a dialog, if it is within
/// another window at all.
const SURFACES: [&str; 3] = ["AXMenu", "AXSheet", "AXWindow"];
/// How far Accessibility and the window list may differ about an edge, in points. A menu's
/// window has a margin around its items.
const MARGIN: f64 = 10.0;

/// An element on the way up to the selected window.
pub(super) struct Step<E> {
    pub element: E,
    /// Whether it is a menu, sheet or dialog.
    pub is_surface: bool,
}

/// Why there is no way up to the selected window.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum NoPath {
    /// It is in another window, sheet or menu.
    Elsewhere,
    Unknown,
}

impl<S: Source> Watch<S> {
    /// From an element up to the selected window, without that window itself.
    pub(super) fn path(&self, from: &S::Element) -> Result<Vec<Step<S::Element>>, NoPath> {
        let window = self.window.as_ref().ok_or(NoPath::Unknown)?;
        let mut path = Vec::new();
        let mut current = from.clone();
        let mut end = NoPath::Unknown;
        for _ in 0..MAX_ANCESTORS {
            if current == *window {
                return Ok(path);
            }
            let role = self.source.role(&current).unwrap_or_default();
            let is_surface = SURFACES.contains(&&*role);
            if is_surface {
                end = NoPath::Elsewhere;
            }
            let parent = if role == "AXApplication" {
                Err(AXError::NoValue)
            } else {
                self.source.parent(&current)
            };
            path.push(Step {
                element: current,
                is_surface,
            });
            current = match parent {
                Ok(parent) => parent,
                Err(AXError::NoValue | AXError::AttributeUnsupported) => return Err(end),
                Err(_) => return Err(NoPath::Unknown),
            };
        }
        Err(NoPath::Unknown)
    }

    /// Whether an element is a sheet or dialog of the selected window, or in one.
    pub(super) fn is_within(&self, element: &S::Element) -> bool {
        self.path(element)
            .is_ok_and(|path| self.surface(&path).is_some())
    }

    /// The first menu, sheet or dialog on the way up, by its index, if the selected app itself
    /// shows everything up to there. A security prompt can be shown by another process inside a
    /// sheet that belongs to the app, and is never tied.
    pub(super) fn surface(&self, path: &[Step<S::Element>]) -> Option<usize> {
        let index = path.iter().position(|step| step.is_surface)?;
        path[..=index]
            .iter()
            .all(|step| self.source.pid(&step.element) == Ok(self.pid))
            .then_some(index)
    }

    /// Whether a window in front of the selected one is a menu, sheet or dialog that belongs to
    /// it. `windows` is front to back.
    pub(super) fn is_tied(&self, windows: &[Window], window: &Window) -> bool {
        // Before asking for anything, because system prompts belong to other processes.
        if window.pid != self.pid {
            return false;
        }
        // The lookup finds only what is in front, such as a menu that is open in a sheet.
        let found: Result<Vec<_>, _> = places(window.frame)
            .into_iter()
            .filter(|place| frontmost(windows, *place).map(|front| front.id) == Some(window.id))
            .map(|place| self.source.control_at(place))
            .collect();
        let Ok(found) = found else {
            return false;
        };
        // Another process may show only a part of it.
        let is_own = |element| self.source.pid(element) == Ok(self.pid);
        if !found.iter().all(is_own) {
            return false;
        }
        let Some(path) = found.first().and_then(|first| self.path(first).ok()) else {
            return false;
        };
        // Otherwise the lookup went through this window to something behind it.
        self.surface(&path)
            .is_some_and(|index| self.is_at(&path[index].element, window.frame))
    }

    /// Whether Accessibility puts an element where the window list has a window.
    pub(super) fn is_at(&self, element: &S::Element, frame: CGRect) -> bool {
        let Some(found) = self.source.frame(element) else {
            return false;
        };
        let near = |a: f64, b: f64| (a - b).abs() <= MARGIN;
        let end = |frame: CGRect| {
            (
                frame.origin.x + frame.size.width,
                frame.origin.y + frame.size.height,
            )
        };
        near(found.origin.x, frame.origin.x)
            && near(found.origin.y, frame.origin.y)
            && near(end(found).0, end(frame).0)
            && near(end(found).1, end(frame).1)
    }
}

/// The centre of a window, then places nearer to its corners.
fn places(frame: CGRect) -> [CGPoint; 5] {
    [(0.5, 0.5), (0.2, 0.2), (0.8, 0.2), (0.2, 0.8), (0.8, 0.8)].map(|(x, y)| CGPoint {
        x: frame.origin.x + frame.size.width * x,
        y: frame.origin.y + frame.size.height * y,
    })
}

/// The frontmost window at a point, apart from Demonstral's own, the Dock and the menu bar.
fn frontmost(windows: &[Window], point: CGPoint) -> Option<&Window> {
    let own = std::process::id() as i32;
    windows.iter().find(|window| {
        window.pid != own
            && window.alpha > 0.0
            && !FURNITURE.contains(&window.layer)
            && contains(window.frame, point)
    })
}

#[cfg(test)]
mod tests {
    use demonstral_policy::SuspendReason;

    use super::{
        super::tests::{APP, Fake, OTHER, window},
        *,
    };

    const UNKNOWN: Option<SuspendReason> = Some(SuspendReason::UnknownWindow);
    /// Within window 1, which is 500 by 400 points at 100, 100.
    const SHEET: (f64, f64, f64, f64) = (200.0, 100.0, 300.0, 200.0);
    /// Beyond its lower left corner.
    const MENU: (f64, f64, f64, f64) = (60.0, 450.0, 120.0, 200.0);

    fn active() -> Watch<Fake> {
        let mut watch = Fake::watched();
        watch.source.front.set(APP);
        assert_eq!(watch.check().risk(), None);
        watch
    }

    fn in_view(watch: &mut Watch<Fake>) -> Option<Vec<u32>> {
        let windows = watch.in_view()?;
        Some(windows.iter().map(|window| window.id).collect())
    }

    #[test]
    fn menus_sheets_and_dialogs_within_the_window_do_not_suspend() {
        // A dialog only if the app says that it is within the window.
        for (role, at) in [("AXMenu", MENU), ("AXSheet", SHEET), ("AXWindow", SHEET)] {
            let mut watch = active();
            // Opened by a control, as menus are.
            watch.source.open(2, role, 50, at);
            assert_eq!(watch.check().risk(), None, "{role}");
            assert_eq!(in_view(&mut watch), Some(vec![1, 2]));
            watch.source.close(2);
            assert_eq!(in_view(&mut watch), Some(vec![1]));
        }
    }

    #[test]
    fn a_sheet_that_has_focus_is_the_selected_window() {
        let mut watch = active();
        watch.source.open(2, "AXSheet", 1, SHEET);
        watch.source.focused.set(2);
        assert_eq!(watch.check().risk(), None);
        // Shown by another process.
        watch.source.change(2, |sheet| sheet.pid = OTHER);
        assert_ne!(watch.check().risk(), None);
    }

    #[test]
    fn a_menu_in_a_sheet_and_its_submenu_are_tied_too() {
        let mut watch = active();
        watch.source.open(2, "AXSheet", 1, SHEET);
        // Covers the middle of the sheet.
        watch
            .source
            .open(3, "AXMenu", 2, (300.0, 150.0, 100.0, 100.0));
        // Covers the middle of that menu.
        watch
            .source
            .open(4, "AXMenu", 3, (345.0, 180.0, 100.0, 100.0));
        assert_eq!(watch.check().risk(), None);
        assert_eq!(in_view(&mut watch), Some(vec![1, 2, 3, 4]));
    }

    #[test]
    fn what_is_not_certainly_within_the_window_suspends_and_is_not_in_view() {
        let refused = |what: &str, prepare: &dyn Fn(&Fake)| {
            let mut watch = active();
            prepare(&watch.source);
            assert_eq!(watch.check().risk(), UNKNOWN, "{what}");
            assert_eq!(in_view(&mut watch), None, "{what}");
        };
        // Element 9 is the app itself.
        refused("a dialog or another window of the app", &|app| {
            app.open(2, "AXWindow", 9, SHEET);
            app.add(
                9,
                "AXApplication",
                9,
                window(9, APP, 0, (0.0, 0.0, 0.0, 0.0)).frame,
            );
        });
        refused("a menu that does not say whose it is", &|app| {
            app.open(2, "AXMenu", 1, MENU);
            app.change(2, |menu| menu.parent = Err(AXError::NoValue));
        });
        refused("an app that does not answer", &|app| {
            app.open(2, "AXMenu", 1, MENU);
            app.change(2, |menu| menu.parent = Err(AXError::CannotComplete));
        });
        refused("a window that Accessibility does not know", &|app| {
            let unknown = window(2, APP, 0, SHEET);
            app.on_screen.borrow_mut().insert(0, unknown);
        });
        refused("one that hides a sheet but is not one", &|app| {
            app.open(2, "AXSheet", 1, SHEET);
            let unknown = window(3, APP, 0, (120.0, 100.0, 460.0, 380.0));
            app.on_screen.borrow_mut().insert(0, unknown);
        });
        refused("a popover or suggestion list", &|app| {
            app.open(2, "AXPopover", 1, SHEET);
        });
        refused("a tied menu beside an unknown one", &|app| {
            app.open(2, "AXMenu", 1, MENU);
            app.open(3, "AXMenu", 1, (700.0, 100.0, 100.0, 100.0));
            app.change(3, |menu| menu.parent = Err(AXError::NoValue));
        });
    }

    #[test]
    fn security_prompts_of_the_system_are_never_tied() {
        // In a window of their own, whatever Accessibility would say about it.
        let mut watch = active();
        watch.source.open(2, "AXSheet", 1, SHEET);
        watch.source.on_screen.borrow_mut()[0].pid = OTHER;
        watch.source.was_asked_for_control.set(false);
        assert_eq!(watch.check().risk(), UNKNOWN);
        assert_eq!(in_view(&mut watch), None);
        assert!(!watch.source.was_asked_for_control.get());

        // Inside a sheet of the app, all over it or in a corner.
        for at in [SHEET, (430.0, 240.0, 70.0, 60.0)] {
            let mut watch = active();
            watch.source.open(2, "AXSheet", 1, SHEET);
            let prompt = window(3, APP, 0, at).frame;
            watch.source.add(3, "AXGroup", 2, prompt);
            assert_eq!(watch.check().risk(), None);
            watch.source.change(3, |prompt| prompt.pid = OTHER);
            assert_eq!(watch.check().risk(), UNKNOWN);
            assert_eq!(in_view(&mut watch), None);
        }
    }

    #[test]
    fn something_that_is_just_opening_gets_a_moment_to_become_clear() {
        let mut watch = active();
        watch.source.open(2, "AXSheet", 1, SHEET);
        // Accessibility still has it elsewhere.
        let opened = watch.source.nodes.borrow()[&2].frame;
        watch
            .source
            .change(2, |sheet| sheet.frame.origin.y -= 150.0);
        // Not in view meanwhile, so there is no image of it.
        assert_eq!(in_view(&mut watch), None);
        *watch.source.while_waiting.borrow_mut() = Some(Box::new(move |app| {
            app.change(2, |sheet| sheet.frame = opened);
        }));
        assert_eq!(watch.check().risk(), None);

        // A window of another app gets none.
        let mut watch = active();
        let other = window(3, OTHER, 0, SHEET);
        watch.source.on_screen.borrow_mut().insert(0, other);
        *watch.source.while_waiting.borrow_mut() = Some(Box::new(|_| panic!("waited")));
        assert_eq!(watch.check().risk(), UNKNOWN);
    }
}
