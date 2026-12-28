//! Which of the selected windows is in use, and whether that one may be captured.

use std::time::Instant;

use demonstral_policy::{Surroundings, SuspendReason, WindowOwnership};
use objc2_core_foundation::CGPoint;

use super::{
    Focused, Found, OPENING, Seen, Selection, Source, Watch,
    look::{Controls, topmost},
};
use crate::Window;

/// The result of checking everything once.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub surroundings: Surroundings,
    /// The selected window that is in use. `None` if nothing may be captured.
    pub active: Option<ActiveWindow>,
    /// A window of a selected app that is not selected itself and is in use instead, if it is
    /// certain which one that is. Says nothing else about it. It stays while Demonstral itself is
    /// active, so that the user can add it there.
    pub unselected: Option<u32>,
}

/// A selected window that is in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveWindow {
    pub id: u32,
    pub title: Option<String>,
}

impl Checked {
    /// Nothing may be captured, for the reason that these surroundings give.
    fn refused(surroundings: Surroundings) -> Self {
        Self {
            surroundings,
            active: None,
            unselected: None,
        }
    }

    pub fn risk(&self) -> Option<SuspendReason> {
        self.surroundings.risk()
    }

    fn is_in(&self, id: u32) -> bool {
        self.active.as_ref().is_some_and(|active| active.id == id)
    }
}

/// Watches over all selected windows.
pub(super) struct Group<S: Source> {
    selection: Selection,
    /// In the order in which they were selected.
    pub(super) watches: Vec<Watch<S>>,
    /// Reaches an app by its process ID.
    source: fn(i32) -> S,
    /// The last window that `Checked::unselected` gave.
    unselected: Option<u32>,
    /// The window in which the focus was looked for last.
    focus_in: Option<u32>,
    /// Whether nothing is known yet about the focus in that window.
    has_arrived: bool,
}

impl<S: Source> Group<S> {
    pub(super) fn new(selection: Selection, source: fn(i32) -> S) -> Self {
        let mut group = Self {
            selection,
            watches: Vec::new(),
            source,
            unselected: None,
            focus_in: None,
            has_arrived: true,
        };
        group.update();
        group
    }

    /// Includes what the user has added since.
    fn update(&mut self) {
        for (id, pid) in self.selection.windows() {
            if !self.watches.iter().any(|on| (on.id, on.pid) == (id, pid)) {
                self.watches.push(Watch::new(id, pid, (self.source)(pid)));
            }
        }
    }

    /// The window that was in use last, by its index.
    fn current(&self) -> Option<usize> {
        match self.selection.active() {
            Some(id) => self.watches.iter().position(|watch| watch.id == id),
            None => (self.watches.len() == 1).then_some(0),
        }
    }

    /// If something of the selected app has just opened in front of the window, or the user is
    /// just moving to another selected window, waits a little for it to become clear what it is.
    pub(super) fn check(&mut self) -> Checked {
        let started = Instant::now();
        loop {
            let (checked, is_opening) = self.check_once();
            if !is_opening
                || checked.risk() != Some(SuspendReason::UnknownWindow)
                || started.elapsed() >= OPENING
            {
                return checked;
            }
            self.watches[0].source.wait();
        }
    }

    /// Also returns whether the doubt may be over in a moment.
    pub(super) fn check_once(&mut self) -> (Checked, bool) {
        self.update();
        let mut surroundings = Surroundings {
            active: WindowOwnership::Unknown,
            ..Surroundings::SAFE
        };
        let last = self.selection.active();
        let Some(source) = self.watches.first().map(|watch| &watch.source) else {
            surroundings.window_exists = false;
            return (Checked::refused(surroundings), false);
        };
        surroundings.has_permissions = source.has_permissions();
        surroundings.secure_input = source.secure_input();
        let windows = source.on_screen_windows();
        let front = source.frontmost_app();
        // Without permissions, whatever Accessibility says about the windows means nothing.
        if !surroundings.has_permissions {
            let mut watches = self.watches.iter();
            surroundings.window_exists = watches
                .any(|watch| watch.selected(&windows).is_some() || watch.exists_off_screen());
            return (Checked::refused(surroundings), false);
        }

        let watches = self.watches.iter_mut();
        let seen: Vec<_> = watches
            .map(|watch| {
                let is_last = last == Some(watch.id);
                watch.see(&windows, front, is_last)
            })
            .collect();
        let exists = seen.iter().any(|seen| seen.exists);
        let of_last = self.watches.iter().zip(&seen);
        let has_closed = last.filter(|last| {
            let mut of_last = of_last.filter(|(watch, _)| watch.id == *last);
            of_last.any(|(_, seen)| !seen.exists)
        });
        if let Some(id) = has_closed
            && exists
        {
            // Reported once. That suspends the recording until the user resumes it, which they
            // can do in the windows that are left.
            self.selection.forget_active(id);
        }
        surroundings.window_exists = exists && has_closed.is_none();
        let Some(pid) = front.filter(|_| surroundings.window_exists) else {
            return (Checked::refused(surroundings), false);
        };

        let is_in_front = |index: &usize| self.watches[*index].pid == pid;
        let in_front: Vec<_> = (0..seen.len()).filter(is_in_front).collect();
        let first = |is_wanted: &dyn Fn(&Seen) -> bool| {
            let mut indices = in_front.iter().copied();
            indices.find(|index| is_wanted(&seen[*index]))
        };
        let used = first(&|seen| seen.active == WindowOwnership::Selected)
            // Known to be in use, but not whether it may be captured.
            .or_else(|| first(&|seen| seen.has_focus))
            .or_else(|| first(&|seen| seen.active == WindowOwnership::Unselected))
            .or_else(|| first(&|_| true));
        let Some(used) = used else {
            // None of the selected apps is active.
            surroundings.active = WindowOwnership::Unselected;
            if pid != std::process::id() as i32 {
                self.unselected = None;
            }
            let checked = Checked {
                unselected: self.unselected,
                ..Checked::refused(surroundings)
            };
            return (checked, false);
        };
        let watch = &self.watches[used];
        let seen = &seen[used];
        surroundings.active = seen.active;
        surroundings.focus = seen.focus;
        // The permission check can be slower to notice.
        surroundings.has_permissions = !seen.is_refused;

        self.unselected = (seen.active == WindowOwnership::Unselected)
            .then(|| watch.other(&windows))
            .flatten()
            .filter(|id| !self.watches.iter().any(|watch| watch.id == *id));
        let is_moving = last.is_some_and(|last| last != watch.id);
        // The last window can have closed since the windows were listed, which is what made this
        // one active. Once this one counts as the last, nobody would notice.
        if is_moving
            && surroundings.risk().is_none()
            && let Some(id) = last
            && let Some(left) = self.watches.iter().find(|watch| watch.id == id)
            && left.has_closed()
        {
            self.selection.forget_active(id);
            surroundings.window_exists = false;
            return (Checked::refused(surroundings), false);
        }
        let active = surroundings.risk().is_none().then(|| {
            self.selection.set_active(watch.id);
            ActiveWindow {
                id: watch.id,
                title: watch.title(&windows),
            }
        });
        let checked = Checked {
            surroundings,
            active,
            unselected: self.unselected,
        };
        (checked, seen.is_opening || is_moving)
    }

    /// What `Watch::in_view` says about the window that was in use last.
    pub(super) fn in_view(&mut self) -> Option<Vec<Window>> {
        self.update();
        let current = self.current()?;
        self.watches[current].in_view()
    }

    pub(super) fn forget_focus(&mut self) {
        for watch in &mut self.watches {
            watch.last_focused = None;
        }
    }
}

impl<S: Controls> Group<S> {
    pub(super) fn look(&mut self, point: CGPoint, receiver: Option<u32>) -> Found {
        self.update();
        let last = self.selection.active();
        let mut found = Found::Elsewhere;
        let mut sought = None;
        for index in self.candidates(point, receiver) {
            let watch = &mut self.watches[index];
            match watch.seek(point, receiver) {
                Ok(new) => {
                    // What cannot be tied to this window may belong to another.
                    let is_final = !matches!(
                        new.target.as_ref().map_err(|refused| &**refused),
                        Err(Found::Elsewhere | Found::Unchecked)
                    );
                    if is_final || sought.is_none() {
                        sought = Some((watch.id, new));
                    }
                    if is_final {
                        break;
                    }
                }
                Err(refused) if *refused == Found::Elsewhere => {}
                Err(refused) => found = *refused,
            }
        }
        let Some((id, sought)) = sought else {
            return found;
        };
        let mut checked = self.check();
        // A press in another selected window than the last one is what makes it active, and that
        // takes a moment. If it does not become active, such as when it is scrolled in the
        // background, that is not recorded.
        let is_moving = last.is_some_and(|last| last != id) && sought.target.is_ok();
        let started = Instant::now();
        while is_moving
            && !checked.is_in(id)
            && checked.risk().is_none_or(SuspendReason::resumes_by_itself)
            && started.elapsed() < OPENING
        {
            self.watches[0].source.wait();
            checked = self.check();
        }
        if checked.risk().is_some() {
            Found::Unsafe(checked.surroundings)
        } else if sought.target.is_ok() && !checked.is_in(id) {
            Found::Unchecked
        } else {
            sought.into_found(id)
        }
    }

    /// The windows that something at this point can belong to, by their index, the likeliest
    /// first.
    fn candidates(&self, point: CGPoint, receiver: Option<u32>) -> Vec<usize> {
        let id_of = |index: usize| self.watches[index].id;
        let mut indices: Vec<_> = (0..self.watches.len()).collect();
        if indices.len() > 1 {
            let windows = self.watches[0].source.on_screen_windows();
            let pressed = receiver.or_else(|| Some(topmost(&windows, point)?.id));
            if let Some(index) = indices.iter().find(|index| Some(id_of(**index)) == pressed) {
                return vec![*index];
            }
            let last = self.selection.active();
            indices.sort_by_key(|index| Some(id_of(*index)) != last);
        }
        indices
    }

    pub(super) fn focused(&mut self) -> Focused {
        self.update();
        let Some(current) = self.current() else {
            return Focused::Unchecked;
        };
        let id = self.watches[current].id;
        if self.focus_in != Some(id) {
            // Going back to a field in another window is a new visit.
            self.forget_focus();
            self.focus_in = Some(id);
            self.has_arrived = true;
        }
        let (control, found) = match self.watches[current].seek_focused() {
            Ok(sought) => sought,
            Err(focused) => {
                if matches!(*focused, Focused::Nowhere | Focused::Unchanged) {
                    self.has_arrived = false;
                }
                return *focused;
            }
        };
        // It can have moved on to a secure field, or to another window. Then nothing of this is
        // kept.
        let checked = self.check();
        if checked.risk().is_some() {
            self.forget_focus();
            return Focused::Unsafe(checked.surroundings);
        }
        if !checked.is_in(id) {
            self.forget_focus();
            return Focused::Unchecked;
        }
        let mut focused = found;
        let is_known = matches!(focused, Focused::Nowhere | Focused::Moved { .. });
        self.watches[current].last_focused = is_known.then_some(control);
        if let Focused::Moved { is_arrival, .. } = &mut focused {
            *is_arrival = self.has_arrived;
        }
        self.has_arrived &= !is_known;
        focused
    }
}

#[cfg(test)]
mod tests {
    use demonstral_policy::SuspendReason as R;

    use super::{
        super::tests::{APP, Control, Fake, OTHER, window},
        *,
    };
    use crate::accessibility::Secure;

    /// Of window 2. Window 1 is 500 by 400 points at 100, 100.
    const BESIDE: (f64, f64, f64, f64) = (700.0, 100.0, 500.0, 400.0);
    /// In window 2.
    const AT: CGPoint = CGPoint { x: 730.0, y: 150.0 };

    /// Windows 1 and 2 are selected, and window 1 is in use. The second belongs to `pid`.
    fn two(pid: i32) -> Group<Fake> {
        let (first, second) = (Fake::new(1, APP), Fake::new(2, pid));
        let beside = window(2, pid, 0, BESIDE);
        *second.open.borrow_mut() = vec![beside.clone()];
        let button = Control {
            role: Ok("AXButton".into()),
            title: Ok("Approve".into()),
            parent: Ok(2),
            ..Control::default()
        };
        *second.control.borrow_mut() = button;
        let mut group = Fake::group(vec![first, second]);
        each(&group, |fake| {
            let front = fake.on_screen.borrow()[0].clone();
            let other = if front.id == 1 {
                beside.clone()
            } else {
                window(1, APP, 0, FIRST)
            };
            fake.on_screen.borrow_mut().push(other);
            if front.id == 2 {
                fake.on_screen.borrow_mut()[0] = beside.clone();
            }
        });
        use_window(&group, 1, APP);
        assert_eq!(active(&mut group), Ok(1));
        group
    }

    const FIRST: (f64, f64, f64, f64) = (100.0, 100.0, 500.0, 400.0);

    /// Both stand for the same screen.
    fn each(group: &Group<Fake>, change: impl Fn(&Fake)) {
        for watch in &group.watches {
            change(&watch.source);
        }
    }

    fn use_window(group: &Group<Fake>, id: u32, pid: i32) {
        for watch in &group.watches {
            watch.source.front.set(pid);
            // An app that is not active keeps its focused window.
            if watch.pid == pid {
                watch.source.focused.set(id);
            }
        }
    }

    fn result(checked: Checked) -> Result<u32, R> {
        match (checked.risk(), checked.active) {
            (None, Some(active)) => Ok(active.id),
            (Some(reason), None) => Err(reason),
            other => panic!("{other:?}"),
        }
    }

    fn active(group: &mut Group<Fake>) -> Result<u32, R> {
        result(group.check())
    }

    #[test]
    fn every_selected_window_may_be_in_use_and_nothing_else() {
        for pid in [APP, OTHER] {
            let mut group = two(pid);
            for id in [2, 1, 2] {
                use_window(&group, id, if id == 1 { APP } else { pid });
                assert_eq!(active(&mut group), Ok(id));
                let in_view = group.in_view().unwrap();
                assert_eq!(in_view.iter().map(|on| on.id).collect::<Vec<_>>(), [id]);
            }
            // Another app, and back.
            use_window(&group, 2, 99);
            assert_eq!(active(&mut group), Err(R::OutsideScope));
            use_window(&group, 1, APP);
            assert_eq!(active(&mut group), Ok(1));
        }
    }

    #[test]
    fn a_window_that_is_becoming_active_gets_a_moment() {
        let mut group = two(OTHER);
        use_window(&group, 3, OTHER);
        // What has focus does not say whose it is until later.
        group.watches[1].source.is_ordinary.set(false);
        *group.watches[0].source.while_waiting.borrow_mut() = Some(Box::new(|_| {}));
        assert_eq!(result(group.check_once().0), Err(R::UnknownWindow));
        assert!(group.check_once().1, "it may be over in a moment");
        assert_eq!(
            active(&mut group),
            Err(R::UnknownWindow),
            "but not for long"
        );
        assert!(group.watches[0].source.while_waiting.borrow().is_none());
    }

    /// Opens window 3 of the first app, which is not selected, and goes there.
    fn open_unselected(group: &Group<Fake>, at: (f64, f64, f64, f64)) {
        each(group, |fake| {
            let new = window(3, APP, 0, at);
            fake.add(3, "AXWindow", 9, new.frame);
            fake.hits.borrow_mut().clear();
            fake.on_screen.borrow_mut().insert(0, new);
        });
        use_window(group, 3, APP);
    }

    #[test]
    fn a_new_window_of_a_selected_app_suspends_and_can_be_offered() {
        let mut group = two(OTHER);
        open_unselected(&group, (100.0, 600.0, 300.0, 200.0));
        let checked = group.check();
        assert_eq!(checked.risk(), Some(R::OutsideScope));
        assert_eq!((checked.active, checked.unselected), (None, Some(3)));
        // Nothing of it can be looked at.
        let at = CGPoint { x: 130.0, y: 650.0 };
        assert!(matches!(group.look(at, Some(3)), Found::Elsewhere));
        assert!(!group.watches[0].source.was_asked_for_control.get());
        assert!(matches!(
            group.focused(),
            Focused::Unsafe(_) | Focused::Nowhere
        ));
        // While the user is in Demonstral to add it, but not in any other app.
        use_window(&group, 1, std::process::id() as i32);
        assert_eq!(group.check().unselected, Some(3));
        use_window(&group, 1, 99);
        assert_eq!(group.check().unselected, None);
        use_window(&group, 1, std::process::id() as i32);
        assert_eq!(group.check().unselected, None);
        use_window(&group, 1, APP);
        let checked = group.check();
        assert_eq!((result(checked.clone()), checked.unselected), (Ok(1), None));
    }

    #[test]
    fn a_new_window_is_offered_while_the_selected_one_is_minimised_or_closed() {
        for is_closed in [false, true] {
            let mut group = two(OTHER);
            each(&group, |fake| {
                if is_closed {
                    fake.close(1);
                } else {
                    fake.minimise(1);
                }
            });
            open_unselected(&group, (100.0, 600.0, 300.0, 200.0));
            if is_closed {
                assert_eq!(active(&mut group), Err(R::WindowClosed), "reported first");
            }
            for _ in 0..2 {
                let checked = group.check();
                assert_eq!(checked.risk(), Some(R::OutsideScope));
                assert_eq!((checked.active, checked.unselected), (None, Some(3)));
            }
            // A dialog does not say whose it is.
            group.watches[0].source.is_ordinary.set(false);
            let checked = group.check();
            assert_eq!(checked.risk(), Some(R::UnknownWindow));
            assert_eq!(checked.unselected, None);
            group.watches[0].source.is_ordinary.set(true);
            // Once the user has added it, it can be recorded.
            let added = Fake::new(3, APP);
            *added.on_screen.borrow_mut() = group.watches[0].source.on_screen.borrow().clone();
            let new = added.on_screen.borrow()[0].clone();
            *added.open.borrow_mut() = vec![new];
            added.front.set(APP);
            group.selection.add(3, APP);
            group.watches.push(Watch::new(3, APP, added));
            assert_eq!(active(&mut group), Ok(3));
        }
    }

    #[test]
    fn what_cannot_be_told_from_a_minimised_window_is_not_offered() {
        // In the place of the selected window, which was never identified.
        let mut group = two(OTHER);
        group.watches[0].window = None;
        each(&group, |fake| fake.minimise(1));
        open_unselected(&group, FIRST);
        let checked = group.check();
        assert_eq!(checked.risk(), Some(R::UnknownWindow));
        assert_eq!(checked.unselected, None);
        // Two windows in the same place.
        let at = (100.0, 600.0, 300.0, 200.0);
        let mut group = two(OTHER);
        each(&group, |fake| fake.minimise(1));
        open_unselected(&group, at);
        each(&group, |fake| {
            fake.on_screen.borrow_mut().push(window(4, APP, 0, at));
        });
        let checked = group.check();
        assert_eq!(checked.risk(), Some(R::UnknownWindow));
        assert_eq!(checked.unselected, None);
    }

    #[test]
    fn a_window_that_could_be_another_one_is_not_offered() {
        let mut group = two(OTHER);
        let at = (100.0, 600.0, 300.0, 200.0);
        open_unselected(&group, at);
        each(&group, |fake| {
            fake.on_screen.borrow_mut().push(window(4, APP, 0, at));
        });
        let checked = group.check();
        assert_eq!(checked.risk(), Some(R::OutsideScope));
        assert_eq!(checked.unselected, None);
    }

    #[test]
    fn closing_the_window_in_use_is_reported_once_if_others_are_left() {
        let mut group = two(APP);
        each(&group, |fake| fake.close(1));
        use_window(&group, 2, APP);
        assert_eq!(active(&mut group), Err(R::WindowClosed));
        assert_eq!(
            active(&mut group),
            Ok(2),
            "which only ends it if the user resumes"
        );
        // The last one.
        each(&group, |fake| fake.close(2));
        for _ in 0..3 {
            assert_eq!(active(&mut group), Err(R::WindowClosed));
        }
    }

    #[test]
    fn closing_the_window_in_use_during_a_check_is_not_taken_for_a_move() {
        for is_identified in [true, false] {
            let mut group = two(APP);
            // Closing window 1 makes the one beside it active, after the windows were listed.
            use_window(&group, 2, APP);
            group.watches[0].source.closes_during_check.set(Some(1));
            if !is_identified {
                group.watches[0].window = None;
            }
            let (checked, _) = group.check_once();
            assert_eq!(result(checked), Err(R::WindowClosed));
            assert_eq!(group.selection.active(), None);
            assert_eq!(
                active(&mut group),
                Ok(2),
                "only the user resumes after that"
            );
        }
    }

    #[test]
    fn leaving_a_window_that_is_minimised_meanwhile_is_a_move() {
        let mut group = two(APP);
        use_window(&group, 2, APP);
        each(&group, |fake| fake.minimise(1));
        assert_eq!(active(&mut group), Ok(2));
    }

    #[test]
    fn closing_a_window_that_is_not_in_use_changes_nothing() {
        let mut group = two(OTHER);
        each(&group, |fake| fake.close(2));
        assert_eq!(active(&mut group), Ok(1));
        // Also not once the user is in another app.
        use_window(&group, 1, 99);
        assert_eq!(active(&mut group), Err(R::OutsideScope));
        each(&group, |fake| fake.close(1));
        assert_eq!(active(&mut group), Err(R::WindowClosed));
    }

    #[test]
    fn a_press_in_another_selected_window_waits_until_that_is_active() {
        for receiver in [Some(2), None] {
            let mut group = two(OTHER);
            each(&group, |fake| fake.app_at.set(Ok(OTHER)));
            *group.watches[0].source.while_waiting.borrow_mut() = Some(Box::new(|fake| {
                fake.front.set(OTHER);
            }));
            let Found::Inside { window, target, .. } = group.look(AT, receiver) else {
                panic!("not recorded");
            };
            assert_eq!(window, 2);
            assert!(format!("{target:?}").contains("Approve"));
        }
    }

    #[test]
    fn what_is_used_in_the_background_is_marked_and_does_not_suspend() {
        let mut group = two(OTHER);
        assert_eq!(group.look(AT, Some(2)), Found::Unchecked);
        assert_eq!(active(&mut group), Ok(1));
    }

    #[test]
    fn a_secure_field_in_another_selected_window_still_suspends() {
        let mut group = two(OTHER);
        use_window(&group, 2, OTHER);
        group.watches[1].source.focused_secure.set(Secure::Yes);
        assert_eq!(active(&mut group), Err(R::SecureField));
    }

    #[test]
    fn the_first_look_at_the_focus_in_a_window_is_an_arrival() {
        let mut group = two(OTHER);
        for watch in &group.watches {
            watch.source.focused_element.set(Ok(50));
        }
        let mut arrivals = Vec::new();
        for id in [1, 2, 1] {
            use_window(&group, id, if id == 1 { APP } else { OTHER });
            if id == 1 {
                let field = Control {
                    role: Ok("AXTextField".into()),
                    ..Control::default()
                };
                *group.watches[0].source.control.borrow_mut() = field;
            }
            active(&mut group).unwrap();
            let Focused::Moved {
                window, is_arrival, ..
            } = group.focused()
            else {
                panic!("nothing found in window {id}");
            };
            arrivals.push((window, is_arrival));
            assert_eq!(group.focused(), Focused::Unchanged);
        }
        assert_eq!(arrivals, [(1, true), (2, true), (1, true)]);
        // The user goes on, and only a check has yet to notice.
        use_window(&group, 2, OTHER);
        group.watches[0].last_focused = None;
        assert_eq!(group.focused(), Focused::Unchecked);
        assert!(matches!(group.focused(), Focused::Moved { window: 2, .. }));
    }
}
