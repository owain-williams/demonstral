//! The keyboard and VoiceOver in a review.

use super::*;
use crate::workspace::keyboard_tests::{focused, label, stops, tab_to, tree};

/// Everything that VoiceOver is told about, as roles and labels. Building it fails if two elements
/// have the same ID, because one of them would be left out.
fn roles(cx: &mut VisualTestContext) -> Vec<(String, String)> {
    let tree = tree(cx);
    let nodes = tree["nodes"].as_object().unwrap().values();
    let text = |node: &serde_json::Value, name: &str| {
        let text = node["aria"][name].as_str();
        text.unwrap_or_default().to_string()
    };
    nodes
        .map(|node| (text(node, "role"), text(node, "label")))
        .collect()
}

fn selected_area(cx: &mut VisualTestContext) -> String {
    let (role, label) = focused(cx);
    assert_eq!(role, "Group");
    label.split(',').next().unwrap().into()
}

#[gpui::test]
fn every_control_of_a_review_can_be_reached_and_is_labelled(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    for button in ["Show workflow details", "Show inputs"] {
        tab_to(button, cx);
        press("enter", cx);
    }
    for (width, height) in [(1280., 1000.), (560., 400.)] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        let stops = stops(cx);
        for wanted in [
            "Back to library",
            "Export…",
            "Next undecided",
            "Steps",
            "Annotate the before image",
            "Redact the before image",
            "Goal",
            "Trigger and context",
            "Add input",
            "Instruction",
            "Stop here for human approval",
            "Mark reviewed",
            "Exclude step",
            "Play the recording for review",
            "Recording timeline",
        ] {
            assert!(
                stops.iter().any(|stop| stop == wanted),
                "{wanted} is not in {stops:?}"
            );
        }
        for (role, label) in roles(cx) {
            let is_control = ["Button", "CheckBox", "RadioButton", "Slider", "TextInput"];
            assert!(!is_control.contains(&&*role) || !label.is_empty(), "{role}");
        }
    }
}

#[gpui::test]
fn the_export_screen_and_the_editors_have_no_element_twice(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    click("redact-before", cx);
    assert_eq!(label(cx), "Add area");
    press("enter", cx);
    roles(cx);
    press("escape", cx);
    click("annotate-before", cx);
    click("add-label", cx);
    cx.simulate_input("Here");
    roles(cx);
    press("escape", cx);
    click("open-export", cx);
    assert_eq!(label(cx), "Back to steps");
    // Before and after everything is reviewed.
    roles(cx);
    click("toggle-preview", cx);
    wait_for_save(cx);
    roles(cx);
    press("escape", cx);
    ready_to_export(&fixture, cx);
    roles(cx);
    stops(cx);
}

#[gpui::test]
fn the_area_with_the_focus_is_the_one_that_is_removed(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    click("redact-before", cx);
    for _ in 0..3 {
        click("add-area", cx);
    }
    assert_eq!(selected_area(cx), "Area 3 of 3");
    let last = area("area-2", cx);
    press("shift-tab", cx);
    press("shift-tab", cx);
    assert_eq!(selected_area(cx), "Area 1 of 3");
    let second = area("area-1", cx);
    // Backwards, because the way forward goes through the other areas.
    press("shift-tab", cx);
    press("shift-tab", cx);
    assert_eq!(label(cx), "Remove selected area, area 1");
    press("enter", cx);
    assert_near(area("area-0", cx), second);
    assert_near(area("area-1", cx), last);
    assert_eq!(selected_area(cx), "Area 1 of 2");
}

#[gpui::test]
fn an_area_stays_in_view_while_the_keyboard_moves_it(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    cx.simulate_resize(size(px(560.), px(400.)));
    cx.run_until_parked();
    tab_to("Redact the before image", cx);
    press("enter", cx);
    press("enter", cx);
    let is_in_view = |cx: &mut VisualTestContext| is_in_small_view("area-0", cx);
    assert!(is_in_view(cx));
    for key in ["down", "up"] {
        for _ in 0..80 {
            press(key, cx);
        }
        assert!(is_in_view(cx), "{key}");
    }
    // Down again, so that the controls and the area do not fit in the window together.
    for _ in 0..80 {
        press("down", cx);
    }
    // It stays selected while a button has the focus.
    tab_to("Add area", cx);
    assert!(!is_in_view(cx));
    while !label(cx).starts_with("Area 1") {
        press("tab", cx);
    }
    assert!(is_in_view(cx));

    // What gets the focus after a removal is shown too.
    tab_to("Add area", cx);
    press("enter", cx);
    assert!(selected_area(cx).starts_with("Area 2"));
    for _ in 0..80 {
        press("up", cx);
    }
    assert!(!is_in_view(cx));
    press("delete", cx);
    assert_eq!(selected_area(cx), "Area 1 of 1");
    assert!(is_in_view(cx));
}

#[gpui::test]
fn annotating_with_the_keyboard_stays_at_the_image(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    for (width, height) in [(1280., 800.), (560., 400.)] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        tab_to("Annotate the before image", cx);
        press("enter", cx);
        assert_eq!(label(cx), "Done");
        assert!(cx.debug_bounds("annotated").unwrap().top() >= px(72.));
        // Closes the editor, and not the review.
        press("escape", cx);
        assert!(cx.debug_bounds("annotated").is_none());
        assert!(cx.debug_bounds("annotate-before").is_some());
    }

    tab_to("Annotate the before image", cx);
    press("enter", cx);
    tab_to("Add highlight", cx);
    press("enter", cx);
    for _ in 0..80 {
        press("down", cx);
    }
    assert!(is_in_small_view("annotation-0", cx));
    tab_to("Done", cx);
    assert!(!is_in_small_view("annotation-0", cx));
    while !label(cx).starts_with("Highlight") {
        press("tab", cx);
    }
    assert!(is_in_small_view("annotation-0", cx));

    // Without any annotation left, the focus stays in the editor.
    press("delete", cx);
    assert_eq!(label(cx), "Done");
    press("escape", cx);
    assert!(cx.debug_bounds("annotated").is_none());
    assert!(cx.debug_bounds("annotate-before").is_some());
}

/// Whether all of it can be seen below the header of a window that is 400 points high.
fn is_in_small_view(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    let bounds = cx.debug_bounds(selector).unwrap();
    bounds.top() >= px(72.) && bounds.bottom() <= px(400.)
}

#[gpui::test]
fn voiceover_can_move_along_the_timeline(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    let tree = tree(cx);
    let nodes = tree["nodes"].as_object().unwrap().values();
    let slider = nodes
        .map(|node| &node["aria"])
        .find(|aria| aria["role"] == "Slider")
        .unwrap();
    let actions = slider["on_action"].to_string();
    assert!(actions.contains("Increment") && actions.contains("Decrement"));
    assert!(slider["value"].as_str().unwrap().contains("step-001"));
}
