//! Using the app with the keyboard alone, and what VoiceOver is told about it.

use std::{path::Path, sync::Arc, time::Duration};

use demonstral_engine::{PauseReason, SessionState};
use demonstral_model::Decision;
use demonstral_platform::{HotKey, Permission};
use demonstral_policy::BlockedApp;
use demonstral_storage::SessionStore;
use gpui::{TestAppContext, VisualTestContext, size};
use serde_json::Value;

use super::{
    tests::{click, press, start, start_on},
    *,
};
use crate::system::fake::{FakeMac, press_hot_key, press_shortcut, window};

/// More than any screen has controls.
const MANY: usize = 150;

/// What VoiceOver is told about the window, as it is on screen now.
pub fn tree(cx: &mut VisualTestContext) -> Value {
    cx.simulate_accessibility_activation();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let tree = cx.update(|window, _| window.debug_a11y_tree_json());
    serde_json::from_str(&tree.expect("a screen reader is connected")).unwrap()
}

/// The role and label of what has the focus. Both are empty if that is not a control.
pub fn focused(cx: &mut VisualTestContext) -> (String, String) {
    let tree = tree(cx);
    let node = tree["gpui_focus"].as_str().map(|id| &tree["nodes"][id]);
    let text = |name| {
        let text = node.and_then(|node| node["aria"][name].as_str());
        text.unwrap_or_default().to_string()
    };
    (text("role"), text("label"))
}

pub fn label(cx: &mut VisualTestContext) -> String {
    focused(cx).1
}

/// Presses Tab until something with this label has the focus.
pub fn tab_to(wanted: &str, cx: &mut VisualTestContext) {
    let mut passed = Vec::new();
    for _ in 0..MANY {
        let label = label(cx);
        if label.starts_with(wanted) {
            return;
        }
        passed.push(label);
        press("tab", cx);
    }
    panic!("{wanted} is not among {passed:?}");
}

/// The labels of everything that Tab reaches, in order.
pub fn stops(cx: &mut VisualTestContext) -> Vec<String> {
    let mut stops = Vec::new();
    for _ in 0..MANY {
        press("tab", cx);
        let (role, label) = focused(cx);
        assert!(!role.is_empty() && !label.is_empty(), "after {stops:?}");
        if stops.first() == Some(&label) {
            return stops;
        }
        stops.push(label);
    }
    panic!("never returns to the start: {stops:?}");
}

fn is_in_view(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    let bounds = cx.debug_bounds(selector).unwrap();
    let height = cx.update(|window, _| window.viewport_size().height);
    // Below the header.
    bounds.top() >= px(72.) && bounds.bottom() <= height
}

fn two_apps() -> Arc<FakeMac> {
    let mac = Arc::new(FakeMac::default());
    mac.state().granted = Permission::ALL.to_vec();
    mac.state().active = 2;
    mac.state().windows = vec![
        window(1, "com.apple.Notes", "Notes", "Shopping"),
        window(2, "com.apple.TextEdit", "TextEdit", "Letter"),
    ];
    mac
}

fn wait(ms: u64, cx: &VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

fn state(root: &Path) -> SessionState {
    let summary = SessionStore::new(root).list().unwrap().remove(0).summary;
    summary.unwrap().state
}

#[gpui::test]
fn everything_from_a_new_session_to_its_export_works_with_the_keyboard(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let mac = two_apps();
    let (_, main) = start_on(mac.clone(), root.path(), cx);
    // The smallest window, so that nothing depends on being on screen already.
    main.simulate_resize(size(px(560.), px(400.)));
    main.run_until_parked();

    tab_to("New demonstration", main);
    press("enter", main);
    main.simulate_input("Book a slot");
    tab_to("Create draft", main);
    press("enter", main);
    assert_eq!(label(main), "Back to library");

    tab_to("Letter, TextEdit", main);
    press("space", main);
    tab_to("Shopping, Notes", main);
    press("space", main);
    press("space", main);
    tab_to("Start recording", main);
    press("enter", main);
    assert_eq!(label(main), "Pause");

    // While the recorded app stays active.
    let window = main.window_handle();
    let panel = main.windows().into_iter().find(|w| *w != window).unwrap();
    let mut panel = VisualTestContext::from_window(panel, main);
    wait(1000, main);
    assert!(press_hot_key(HotKey::Panel));
    panel.run_until_parked();
    assert!(panel.update(|window, _| window.is_window_active()));
    assert_eq!(label(&mut panel), "Pause");
    tab_to("Checkpoint label", &mut panel);
    panel.simulate_input("The slot is free");
    tab_to("Checkpoint", &mut panel);
    press("enter", &mut panel);
    wait(3000, &panel);
    // The same shortcut goes back to the recorded app, and so does Escape.
    assert!(press_hot_key(HotKey::Panel));
    panel.run_until_parked();
    assert_eq!(mac.state().panel_left, 1);
    press("escape", &mut panel);
    assert_eq!(mac.state().panel_left, 2);

    assert!(press_shortcut());
    panel.run_until_parked();
    let paused = SessionState::Paused(PauseReason::Manual);
    assert_eq!(state(root.path()), paused);
    tab_to("Resume", &mut panel);
    press("enter", &mut panel);
    tab_to("Stop", &mut panel);
    press("enter", &mut panel);
    wait(1000, main);
    assert_eq!(state(root.path()), SessionState::Review);
    // The shortcuts are given up with the recording.
    assert!(!press_hot_key(HotKey::Panel) && !press_shortcut());

    // Review, which starts at the steps.
    assert_eq!(label(main), "Steps");
    tab_to("Goal", main);
    main.simulate_input("A slot is booked");
    tab_to("Recording timeline", main);
    press("end", main);
    press("home", main);
    press("right", main);
    tab_to("Instruction", main);
    press("cmd-a", main);
    main.simulate_input("Check that the slot is free");
    wait(1000, main);
    tab_to("Mark reviewed", main);
    press("enter", main);
    assert_eq!(label(main), "Undo review");
    wait(1000, main);

    tab_to("Export…", main);
    press("enter", main);
    assert_eq!(label(main), "Back to steps");
    wait(2000, main);
    tab_to("I checked the goal", main);
    press("space", main);
    wait(2000, main);
    tab_to("Export to a folder…", main);
    press("enter", main);
    assert!(main.did_prompt_for_new_path());
    let exported = root.path().join("exported");
    let destination = exported.clone();
    main.simulate_new_path_selection(move |_| Some(destination));
    for _ in 0..20 {
        wait(100, main);
    }
    assert!(exported.join("workflow.md").exists());
    assert_eq!(label(main), "Show in Finder");
    press("enter", main);
    wait(100, main);
    assert_eq!(mac.state().revealed, [exported]);
    press("escape", main);
    assert_eq!(label(main), "Steps");
    press("escape", main);
    // Back where it was opened.
    assert_eq!(label(main), "Open Book a slot");

    let store = SessionStore::new(root.path());
    let id = store.list().unwrap()[0].id;
    let workflow = store.open(id).unwrap().workflow;
    assert_eq!(workflow.steps()[0].decision(), Decision::Reviewed);
}

#[gpui::test]
fn the_focus_goes_somewhere_near_when_a_control_goes(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    SessionStore::new(root.path()).create("One", "").unwrap();
    let mac = two_apps();
    let (_, cx) = start_on(mac.clone(), root.path(), cx);
    click("open-0", cx);

    tab_to("Block TextEdit", cx);
    press("enter", cx);
    assert_eq!(label(cx), "Block Notes", "still among the windows");
    tab_to("Unblock TextEdit", cx);
    press("enter", cx);
    let after = label(cx);
    assert!(!after.is_empty(), "nothing is left there, so it goes on");
    // The window that has the focus closes.
    tab_to("Letter, TextEdit", cx);
    mac.state().windows.pop();
    wait(1000, cx);
    assert_eq!(label(cx), "Block Notes");

    // Start keeps the focus while it is not available, and Tab goes on from there.
    tab_to("Shopping, Notes", cx);
    press("space", cx);
    tab_to("Start recording", cx);
    mac.state().granted.pop();
    wait(1000, cx);
    assert_eq!(label(cx), "Start recording, unavailable");
    press("enter", cx);
    press("shift-tab", cx);
    assert_eq!(label(cx), "Shopping, Notes");

    press("escape", cx);
    tab_to("Delete", cx);
    press("enter", cx);
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(label(cx), "Delete “One”", "where the dialog was opened");
    press("enter", cx);
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert_eq!(label(cx), "New demonstration");
}

#[gpui::test]
fn what_has_the_focus_is_scrolled_into_view(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    for index in 0..12 {
        store.create(&format!("Session {index}"), "").unwrap();
    }
    let mac = two_apps();
    let many = (3..15).map(|id| window(id, "com.apple.TextEdit", "TextEdit", &format!("No. {id}")));
    mac.state().windows.extend(many);
    let (_, cx) = start_on(mac, root.path(), cx);
    cx.simulate_resize(size(px(560.), px(400.)));
    cx.run_until_parked();
    assert!(!is_in_view("delete-11", cx));
    press("tab", cx);
    press("shift-tab", cx);
    assert!(is_in_view("delete-11", cx));
    press("tab", cx);
    assert!(is_in_view("new", cx));

    // The screen scrolls without moving the focus.
    press("end", cx);
    assert!(is_in_view("delete-11", cx));
    press("pageup", cx);
    press("up", cx);
    assert!(!is_in_view("delete-11", cx));
    press("home", cx);
    assert!(is_in_view("new", cx));

    // A session far down has the focus again on returning.
    press("shift-tab", cx);
    press("shift-tab", cx);
    let opened = label(cx);
    press("enter", cx);
    press("escape", cx);
    assert_eq!(label(cx), opened);
    assert!(is_in_view("open-11", cx));
    press("enter", cx);
    tab_to("No. 14, TextEdit", cx);
    assert!(is_in_view("window-14", cx));
    press("space", cx);
    tab_to("Start recording", cx);
    assert!(is_in_view("start", cx));
    press("escape", cx);
    assert_eq!(label(cx), opened);
    // It was changed last, so it comes first now.
    assert!(is_in_view("open-0", cx));
}

#[gpui::test]
fn a_click_never_moves_what_is_clicked(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    for index in 0..12 {
        store.create(&format!("Session {index}"), "").unwrap();
    }
    let (_, cx) = start(root.path(), cx);
    cx.simulate_resize(size(px(560.), px(400.)));
    cx.run_until_parked();
    // One that is only partly in view.
    let rows = [
        "open-0", "open-1", "open-2", "open-3", "open-4", "open-5", "open-6",
    ];
    let bottom = px(400.);
    let cut = rows.into_iter().find(|row| {
        let bounds = cx.debug_bounds(row).unwrap();
        bounds.top() < bottom - px(2.) && bounds.bottom() > bottom - px(8.)
    });
    let row = cut.unwrap_or("open-1");
    let before = cx.debug_bounds(row).unwrap();
    let at = gpui::point(before.center().x, before.top() + px(1.));
    cx.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds(row).unwrap(), before);
}

#[gpui::test]
fn the_motion_setting_is_followed_everywhere(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let mac = Arc::new(FakeMac::default());
    mac.state().reduces_motion = true;
    let (_, cx) = start_on(mac.clone(), root.path(), cx);
    assert!(cx.update(|_, cx| cx.reduce_motion()));
    // Changed in System Settings, from which the user then returns.
    mac.state().reduces_motion = false;
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| cx.reduce_motion()));
}

#[gpui::test]
fn without_its_shortcut_the_panel_says_so(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    SessionStore::new(root.path()).create("One", "").unwrap();
    let mac = two_apps();
    mac.state().is_panel_shortcut_taken = true;
    let (_, cx) = start_on(mac, root.path(), cx);
    click("open-0", cx);
    tab_to("Shopping, Notes", cx);
    press("space", cx);
    tab_to("Start recording", cx);
    press("enter", cx);
    assert!(cx.debug_bounds("no-panel-shortcut").is_some());
    assert!(cx.debug_bounds("no-shortcut").is_none());
    assert!(!press_hot_key(HotKey::Panel));
    assert!(press_shortcut());
}

#[gpui::test]
fn every_control_that_tab_reaches_has_a_role_and_a_label(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    SessionStore::new(root.path()).create("One", "").unwrap();
    let mac = two_apps();
    let services = crate::system::fake::services(root.path(), mac.clone());
    let blocked = BlockedApp {
        bundle_id: "com.example.Mail".into(),
        name: "Mail".into(),
    };
    services.blocked_apps.block(blocked).unwrap();
    let (_, cx) = start_on(mac, root.path(), cx);
    let library = stops(cx);
    assert_eq!(library, ["New demonstration", "Open One", "Delete “One”"]);
    press("cmd-n", cx);
    let form = stops(cx);
    assert_eq!(form, ["Goal (optional)", "Create draft", "Cancel", "Name"]);
    press("escape", cx);
    click("open-0", cx);
    let setup = stops(cx);
    let expected = [
        "Open Settings for Screen Recording",
        "Open Settings for Accessibility",
        "Open Settings for Input Monitoring",
        "Block Notes",
        "Shopping, Notes",
        "Block TextEdit",
        "Letter, TextEdit",
        "Unblock Mail",
        "Back to library",
    ];
    assert_eq!(setup, expected);
}
