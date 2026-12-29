use std::{fs, path::Path, sync::Arc};

use demonstral_engine::SessionState;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, size};

use super::*;
use crate::{
    system::fake::{FakeMac, services, window},
    theme::CurrentAppearance,
};

struct Screen {
    root: tempfile::TempDir,
    id: SessionId,
    mac: Arc<FakeMac>,
    setup: Entity<Setup>,
    cx: VisualTestContext,
}

fn open(
    root: &Path,
    id: SessionId,
    mac: &Arc<FakeMac>,
    cx: &mut TestAppContext,
) -> (Entity<Setup>, VisualTestContext) {
    let services = services(root, mac.clone());
    let is_ready = services.store.open(id).unwrap().summary.state == SessionState::Ready;
    let window = cx.add_window(|window, cx| {
        cx.set_global(CurrentAppearance(window.appearance()));
        Setup::new(services, id, is_ready, ScrollHandle::new(), cx)
    });
    let setup = window.root(cx).unwrap();
    let cx = VisualTestContext::from_window(window.into(), cx);
    cx.simulate_resize(size(px(960.), px(3000.)));
    cx.run_until_parked();
    (setup, cx)
}

impl Screen {
    /// A new draft with every permission, and one window each of Notes and Bitwarden.
    fn new(cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        let root = tempfile::tempdir().unwrap();
        let mac = Arc::new(FakeMac::default());
        mac.state().granted = Permission::ALL.to_vec();
        mac.state().windows = vec![
            window(1, "com.apple.Notes", "Notes", "Shopping"),
            window(2, "com.bitwarden.desktop", "Bitwarden", "Vault"),
            window(
                3,
                "io.github.owain-williams.demonstral",
                "Demonstral",
                "Other",
            ),
        ];
        let id = services(root.path(), mac.clone())
            .store
            .create("Draft", "")
            .unwrap();
        let (setup, cx) = open(root.path(), id, &mac, cx);
        Self {
            root,
            id,
            mac,
            setup,
            cx,
        }
    }

    /// Shows the session again in a new window, as after a restart.
    fn reopen(&mut self) {
        (self.setup, self.cx) = open(self.root.path(), self.id, &self.mac, &mut self.cx);
    }

    fn shows(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    fn click(&mut self, selector: &'static str) {
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not on screen"));
        self.cx
            .simulate_click(bounds.center(), Modifiers::default());
        self.cx.run_until_parked();
    }

    fn wait_for_refresh(&mut self) {
        self.cx.executor().advance_clock(REFRESH);
        self.cx.run_until_parked();
    }

    fn selected(&self) -> Vec<u32> {
        self.setup.read_with(&self.cx, |setup, _| {
            setup.selected.iter().map(|window| window.id).collect()
        })
    }

    fn remaining(&self) -> Vec<String> {
        self.setup.read_with(&self.cx, |setup, _| setup.remaining())
    }

    fn saved_state(&self) -> SessionState {
        let store = services(self.root.path(), self.mac.clone()).store;
        store.open(self.id).unwrap().summary.state
    }
}

#[gpui::test]
fn choosing_a_window_makes_the_draft_ready_and_outlines_it(cx: &mut TestAppContext) {
    let mut screen = Screen::new(cx);
    assert_eq!(screen.remaining(), ["Choose at least one window."]);
    assert_eq!(screen.saved_state(), SessionState::Draft);
    assert!(screen.mac.outlines().is_empty());

    screen.click("window-1");
    assert_eq!(screen.selected(), [1]);
    assert!(screen.remaining().is_empty());
    assert_eq!(screen.saved_state(), SessionState::Ready);
    let frame = screen.mac.state().windows[0].frame;
    assert_eq!(screen.mac.outlines(), [frame]);

    // The outline follows the window, and goes when it closes.
    screen.mac.state().windows[0].frame.x = 500.;
    screen.wait_for_refresh();
    assert_eq!(screen.mac.outlines(), [Frame { x: 500., ..frame }]);
    screen.mac.state().windows.remove(0);
    screen.wait_for_refresh();
    assert!(screen.selected().is_empty());
    assert!(screen.mac.outlines().is_empty());
    assert_eq!(screen.saved_state(), SessionState::Draft);
}

#[gpui::test]
fn several_windows_of_one_or_more_apps_can_be_chosen_and_removed(cx: &mut TestAppContext) {
    let mut screen = Screen::new(cx);
    let ideas = window(9, "com.apple.Notes", "Notes", "Ideas");
    let page = window(5, "com.apple.Safari", "Safari", "Booking");
    let more = [ideas.clone(), page.clone()];
    screen.mac.state().windows.extend(more);
    screen.wait_for_refresh();
    for selector in ["window-9", "window-1", "window-5"] {
        screen.click(selector);
    }
    assert_eq!(screen.selected(), [9, 1, 5]);
    let shopping = screen.mac.state().windows[0].frame;
    assert_eq!(screen.mac.outlines(), [ideas.frame, shopping, page.frame]);

    screen.click("window-1");
    assert_eq!(screen.selected(), [9, 5]);
    assert_eq!(screen.mac.outlines(), [ideas.frame, page.frame]);
    assert_eq!(screen.saved_state(), SessionState::Ready);

    // One that closes is dropped, and the others stay.
    screen.mac.state().windows.retain(|window| window.id != 9);
    screen.wait_for_refresh();
    assert_eq!(screen.selected(), [5]);
    assert_eq!(screen.mac.outlines(), [page.frame]);
    let reason = screen
        .setup
        .read_with(&screen.cx, |setup, _| setup.deselected);
    assert_eq!(reason, Some("A window you chose has closed."));
    screen.click("window-5");
    assert!(screen.selected().is_empty());
    assert_eq!(screen.saved_state(), SessionState::Draft);
}

#[gpui::test]
fn starting_never_leaves_out_a_window_that_has_just_closed(cx: &mut TestAppContext) {
    let mut screen = Screen::new(cx);
    let page = window(5, "com.apple.Safari", "Safari", "Booking");
    screen.mac.state().windows.push(page);
    screen.wait_for_refresh();
    screen.click("window-1");
    screen.click("window-5");
    screen.mac.state().windows.remove(0);
    screen.click("start");
    assert_eq!(screen.selected(), [5]);
    assert_eq!(screen.saved_state(), SessionState::Ready, "not started");
    screen.click("start");
    assert_eq!(
        screen.saved_state(),
        SessionState::Interrupted,
        "nobody took it over"
    );
}

#[gpui::test]
fn a_window_that_is_not_on_screen_has_to_come_back(cx: &mut TestAppContext) {
    let mut screen = Screen::new(cx);
    screen.click("window-1");
    screen.mac.state().windows[0].is_on_screen = false;
    screen.wait_for_refresh();
    assert_eq!(screen.selected(), [1]);
    assert_eq!(screen.remaining().len(), 1);
    assert!(screen.mac.outlines().is_empty());
    assert_eq!(screen.saved_state(), SessionState::Draft);
    screen.mac.state().windows[0].is_on_screen = true;
    screen.wait_for_refresh();
    assert_eq!(screen.saved_state(), SessionState::Ready);
}

#[gpui::test]
fn a_reused_window_id_is_not_mistaken_for_the_chosen_window(cx: &mut TestAppContext) {
    let mut screen = Screen::new(cx);
    screen.click("window-1");
    screen.mac.state().windows[0].pid = 101;
    screen.wait_for_refresh();
    assert!(screen.selected().is_empty());
}

#[gpui::test]
fn each_missing_permission_is_named_until_it_is_granted(cx: &mut TestAppContext) {
    let mut screen = Screen::new(cx);
    screen.click("window-1");
    for permission in Permission::ALL {
        screen
            .mac
            .state()
            .granted
            .retain(|granted| *granted != permission);
        screen.wait_for_refresh();
        assert_eq!(
            screen.remaining(),
            [format!("Turn on {}.", name(permission))]
        );
        assert_eq!(screen.saved_state(), SessionState::Draft);
        // Without titles, windows cannot be told apart.
        assert_eq!(
            screen.shows("window-1"),
            permission != Permission::ScreenRecording
        );

        screen.mac.state().granted.push(permission);
        screen.wait_for_refresh();
        assert!(screen.remaining().is_empty());
        assert_eq!(screen.saved_state(), SessionState::Ready);
    }
    assert!(screen.mac.state().requested.is_empty());
}

#[gpui::test]
fn settings_open_at_the_right_page_and_only_when_asked(cx: &mut TestAppContext) {
    let mut screen = Screen::new(cx);
    let pages = [
        (
            "settings-0",
            Permission::ScreenRecording,
            "Privacy_ScreenCapture",
        ),
        (
            "settings-1",
            Permission::Accessibility,
            "Privacy_Accessibility",
        ),
        (
            "settings-2",
            Permission::InputMonitoring,
            "Privacy_ListenEvent",
        ),
    ];
    for (selector, permission, page) in pages {
        screen.click(selector);
        assert_eq!(screen.mac.state().requested.pop(), Some(permission));
        assert!(screen.mac.state().requested.is_empty());
        let url = screen.cx.opened_url().unwrap();
        assert!(url.ends_with(&format!("?{page}")), "{url}");
    }
}

#[gpui::test]
fn excluded_and_own_windows_cannot_be_chosen(cx: &mut TestAppContext) {
    let mut screen = Screen::new(cx);
    for (id, selector) in [(2, "window-2"), (3, "window-3")] {
        assert!(!screen.shows(selector));
        // Not even by a click that was already on its way.
        screen
            .setup
            .update(&mut screen.cx, |setup, cx| setup.toggle(id, cx));
        assert!(screen.selected().is_empty());
    }
    assert!(
        !screen.shows("unblock-0"),
        "built-in entries have no Unblock"
    );
}

#[gpui::test]
fn a_blocked_app_stays_blocked_until_it_is_unblocked(cx: &mut TestAppContext) {
    let mut screen = Screen::new(cx);
    screen.click("window-1");
    screen.click("block-com.apple.Notes");
    assert!(screen.selected().is_empty());
    assert!(screen.mac.outlines().is_empty());
    assert!(!screen.shows("window-1"));
    assert_eq!(screen.saved_state(), SessionState::Draft);

    screen.reopen();
    assert!(!screen.shows("window-1"));
    screen.click("unblock-0");
    screen.click("window-1");
    assert_eq!(screen.selected(), [1]);
}

#[gpui::test]
fn nothing_can_be_chosen_while_the_blocked_apps_are_unreadable(cx: &mut TestAppContext) {
    let mut screen = Screen::new(cx);
    let settings = screen.root.path().join("Settings");
    fs::create_dir(&settings).unwrap();
    fs::write(settings.join("blocked-apps.json"), "{").unwrap();
    screen.reopen();
    assert!(!screen.shows("window-1"));
    screen
        .setup
        .update(&mut screen.cx, |setup, cx| setup.toggle(1, cx));
    assert!(screen.selected().is_empty());
    assert_eq!(screen.saved_state(), SessionState::Draft);
}

#[gpui::test]
fn a_session_saved_as_ready_needs_a_window_again(cx: &mut TestAppContext) {
    let mut screen = Screen::new(cx);
    screen.click("window-1");
    assert_eq!(screen.saved_state(), SessionState::Ready);
    screen.reopen();
    assert_eq!(screen.remaining(), ["Choose at least one window."]);
    assert_eq!(screen.saved_state(), SessionState::Draft);
}
