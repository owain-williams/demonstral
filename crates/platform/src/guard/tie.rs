//! Which menus, sheets and dialogs belong to a selected window.
//!
//! The window list cannot tell, so this follows an element inside one of them up to the
//! selected window. Only roles, positions and process IDs are read on the way. Whatever cannot
//! be shown to belong to the window does not.

use std::time::{Duration, Instant};

use objc2_application_services::AXError;
use objc2_core_foundation::{CGPoint, CGRect};

use super::{FURNITURE, Source, Watch, look::contains};
use crate::{Selected, Window};

/// Most steps from a control up to its window. Web pages nest deeply.
const MAX_ANCESTORS: usize = 100;
/// The elements that have a window of their own. `AXWindow` is a dialog, if it is within
/// another window at all.
const SURFACES: [&str; 3] = ["AXMenu", "AXSheet", "AXWindow"];
/// How far Accessibility and the window list may differ about an edge, in points. A menu's
/// window has a margin around its items.
const MARGIN: f64 = 10.0;
/// Distance between the places looked at, in points. Anything another process shows that is at
/// least this wide and high is found, unless something covers it.
const SPACING: f64 = 40.0;
/// Longest time for one look at everything in front of the window.
pub(super) const BUDGET: Duration = Duration::from_millis(300);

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
    /// From an element up to the selected window `id`, without that window itself.
    pub(super) fn path(&self, from: &S::Element, id: u32) -> Result<Vec<Step<S::Element>>, NoPath> {
        let window = self.elements.get(&id).ok_or(NoPath::Unknown)?;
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

    /// Whether an element is a sheet or dialog of this selected window, or in one.
    pub(super) fn is_within(&self, element: &S::Element, selected: &Selected) -> bool {
        self.path(element, selected.id)
            .is_ok_and(|path| self.surface(&path, selected.pid).is_some())
    }

    /// The first menu, sheet or dialog on the way up, by its index, if the app `pid` itself
    /// shows everything up to there. A security prompt can be shown by another process inside a
    /// sheet that belongs to the app, and is never tied.
    pub(super) fn surface(&self, path: &[Step<S::Element>], pid: i32) -> Option<usize> {
        let index = path.iter().position(|step| step.is_surface)?;
        path[..=index]
            .iter()
            .all(|step| self.source.pid(&step.element) == Ok(pid))
            .then_some(index)
    }

    /// Whether a window in front of this selected one is a menu, sheet or dialog that belongs to
    /// it. `windows` is front to back. What cannot be established before `until` is not tied.
    pub(super) fn is_tied(
        &mut self,
        windows: &[Window],
        window: &Window,
        selected: &Selected,
        until: Instant,
    ) -> bool {
        // Before asking for anything, because system prompts belong to other processes.
        if window.pid != selected.pid {
            return false;
        }
        if self.shared.contains(&window.id) {
            return false;
        }
        // The lookup finds only what is in front, such as a menu that is open in a sheet.
        let places = places(window.frame);
        let visible: Vec<_> = places
            .iter()
            .filter(|place| frontmost(windows, **place).map(|front| front.id) == Some(window.id))
            .collect();
        // With most of it hidden, too little is known about it.
        if visible.len() * 2 < places.len() {
            return false;
        }
        let mut central = None;
        for place in visible {
            if Instant::now() >= until {
                return false;
            }
            let Ok(found) = self.source.control_at(selected.pid, *place) else {
                return false;
            };
            match self.source.pid(&found) {
                Ok(pid) if pid == selected.pid => {}
                // Another process may show only a part of it.
                Ok(_) => {
                    self.shared.push(window.id);
                    return false;
                }
                Err(_) => return false,
            }
            central.get_or_insert(found);
        }
        let Some(path) = central.and_then(|central| self.path(&central, selected.id).ok()) else {
            return false;
        };
        // Otherwise the lookup went through this window to something behind it.
        self.surface(&path, selected.pid)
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

/// Places all over a window, no more than `SPACING` apart and half of that from its edges. The
/// most central come first.
fn places(frame: CGRect) -> Vec<CGPoint> {
    let along = |start: f64, length: f64| {
        let count = (length / SPACING).ceil().max(1.0);
        (0..count as u32).map(move |index| start + length * (f64::from(index) + 0.5) / count)
    };
    let mut places: Vec<_> = along(frame.origin.y, frame.size.height)
        .flat_map(|y| along(frame.origin.x, frame.size.width).map(move |x| CGPoint { x, y }))
        .collect();
    let centre = CGPoint {
        x: frame.origin.x + frame.size.width / 2.0,
        y: frame.origin.y + frame.size.height / 2.0,
    };
    let distance = |place: &CGPoint| (place.x - centre.x).hypot(place.y - centre.y);
    places.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
    places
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
        super::tests::{APP, Fake, OTHER, select, window},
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
        assert_eq!(watch.check().surroundings.risk(), None);
        watch
    }

    fn in_view(watch: &mut Watch<Fake>) -> Option<Vec<u32>> {
        let windows = watch.in_view(1)?;
        Some(windows.iter().map(|window| window.id).collect())
    }

    #[test]
    fn menus_sheets_and_dialogs_within_the_window_do_not_suspend() {
        // A dialog only if the app says that it is within the window.
        for (role, at) in [("AXMenu", MENU), ("AXSheet", SHEET), ("AXWindow", SHEET)] {
            let mut watch = active();
            // Opened by a control, as menus are.
            watch.source.open(2, role, 50, at);
            assert_eq!(watch.check().surroundings.risk(), None, "{role}");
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
        assert_eq!(watch.check().surroundings.risk(), None);
        // Shown by another process.
        watch.source.change(2, |sheet| sheet.pid = OTHER);
        assert_ne!(watch.check().surroundings.risk(), None);
    }

    #[test]
    fn a_sheet_is_tied_only_to_the_selected_window_it_is_in() {
        // Two selected windows of the app, with a sheet that is in front of both.
        let mut watch = active();
        watch.selection.add(select(3, APP));
        let beside = window(3, APP, 0, (600.0, 100.0, 300.0, 400.0));
        watch.source.open_window(beside);
        watch
            .source
            .open(4, "AXSheet", 3, (500.0, 100.0, 200.0, 200.0));
        for focused in [3, 4] {
            watch.source.focused.set(focused);
            let moment = watch.check();
            assert_eq!(moment.surroundings.risk(), None);
            assert_eq!(moment.window.map(|window| window.id), Some(3));
        }
        let mut in_view = |id| {
            let windows = watch.in_view(id)?;
            Some(windows.iter().map(|window| window.id).collect::<Vec<_>>())
        };
        assert_eq!(in_view(3), Some(vec![3, 4]));
        assert_eq!(in_view(1), None);
        watch.source.focused.set(1);
        assert_eq!(watch.check().surroundings.risk(), UNKNOWN);
    }

    #[test]
    fn a_sheet_of_a_window_that_is_not_selected_stays_out() {
        let mut watch = active();
        let beside = window(3, APP, 0, (700.0, 100.0, 300.0, 400.0));
        watch.source.open_window(beside);
        watch
            .source
            .open(4, "AXSheet", 3, (750.0, 100.0, 200.0, 200.0));
        watch.source.focused.set(4);
        let moment = watch.check();
        assert_ne!(moment.surroundings.risk(), None);
        assert_eq!(moment.window, None);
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
        assert_eq!(watch.check().surroundings.risk(), None);
        assert_eq!(in_view(&mut watch), Some(vec![1, 2, 3, 4]));
    }

    #[test]
    fn what_is_not_certainly_within_the_window_suspends_and_is_not_in_view() {
        let refused = |what: &str, prepare: &dyn Fn(&Fake)| {
            let mut watch = active();
            prepare(&watch.source);
            assert_eq!(watch.check().surroundings.risk(), UNKNOWN, "{what}");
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
        assert_eq!(watch.check().surroundings.risk(), UNKNOWN);
        assert_eq!(in_view(&mut watch), None);
        assert!(!watch.source.was_asked_for_control.get());

        // Inside a sheet of the app, all over it or in a corner.
        for at in [SHEET, (430.0, 240.0, 70.0, 60.0)] {
            let mut watch = active();
            watch.source.open(2, "AXSheet", 1, SHEET);
            let prompt = window(3, APP, 0, at).frame;
            watch.source.add(3, "AXGroup", 2, prompt);
            assert_eq!(watch.check().surroundings.risk(), None);
            watch.source.change(3, |prompt| prompt.pid = OTHER);
            assert_eq!(watch.check().surroundings.risk(), UNKNOWN);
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
        assert_eq!(watch.check().surroundings.risk(), None);

        // A window of another app gets none.
        let mut watch = active();
        let other = window(3, OTHER, 0, SHEET);
        watch.source.on_screen.borrow_mut().insert(0, other);
        *watch.source.while_waiting.borrow_mut() = Some(Box::new(|_| panic!("waited")));
        assert_eq!(watch.check().surroundings.risk(), UNKNOWN);
    }

    #[test]
    fn a_prompt_anywhere_in_a_sheet_is_found() {
        // Near the lower edge of a large sheet, then a small one all over it.
        let mut places = vec![(300.0, 400.0, 200.0, 100.0)];
        for x in (100..=660).step_by(35) {
            places.extend(
                (100..=460)
                    .step_by(45)
                    .map(|y| (f64::from(x), f64::from(y), 40.0, 40.0)),
            );
        }
        for at in places {
            let mut watch = active();
            watch
                .source
                .open(2, "AXSheet", 1, (100.0, 100.0, 600.0, 400.0));
            assert_eq!(watch.check_once().0.surroundings.risk(), None);
            watch
                .source
                .add(3, "AXGroup", 2, window(3, APP, 0, at).frame);
            watch.source.change(3, |prompt| prompt.pid = OTHER);
            assert_eq!(watch.check_once().0.surroundings.risk(), UNKNOWN, "{at:?}");
            assert_eq!(in_view(&mut watch), None, "{at:?}");
        }
    }

    #[test]
    fn a_menu_opened_over_a_prompt_does_not_hide_it() {
        let mut watch = active();
        watch.source.open(2, "AXSheet", 1, SHEET);
        let at = (320.0, 170.0, 60.0, 60.0);
        watch
            .source
            .add(3, "AXGroup", 2, window(3, APP, 0, at).frame);
        watch.source.change(3, |prompt| prompt.pid = OTHER);
        assert_eq!(watch.check_once().0.surroundings.risk(), UNKNOWN);
        watch
            .source
            .open(4, "AXMenu", 2, (300.0, 150.0, 100.0, 100.0));
        assert_eq!(watch.check_once().0.surroundings.risk(), UNKNOWN);
        // Forgotten once both are gone.
        watch.source.close(4);
        watch.source.close(2);
        assert_eq!(watch.check().surroundings.risk(), None);
        assert!(watch.shared.is_empty());
    }

    #[test]
    fn a_sheet_that_is_mostly_covered_is_not_tied() {
        let mut watch = active();
        watch.source.open(2, "AXSheet", 1, SHEET);
        watch
            .source
            .open(3, "AXMenu", 2, (200.0, 100.0, 200.0, 200.0));
        assert_eq!(watch.check().surroundings.risk(), UNKNOWN);
        assert_eq!(in_view(&mut watch), None);
    }

    #[test]
    fn what_cannot_be_looked_at_in_time_is_not_tied() {
        let mut watch = active();
        watch.source.open(2, "AXSheet", 1, SHEET);
        watch.source.lookup_takes.set(BUDGET / 10);
        assert_eq!(watch.check_once().0.surroundings.risk(), UNKNOWN);
    }
}
