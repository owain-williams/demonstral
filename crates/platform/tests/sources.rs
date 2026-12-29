//! Searches the source of everything that ends up in the app for calls that Demonstral must
//! not make, or may make in one place only.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// The Rust sources of every crate in the app, by path from `crates`.
fn sources() -> Vec<(PathBuf, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut folders: Vec<_> = fs::read_dir(&crates)
        .unwrap()
        .map(|entry| entry.unwrap().path().join("src"))
        .collect();
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension() == Some("rs".as_ref()) {
                let text = fs::read_to_string(&path).unwrap();
                found.push((path.strip_prefix(&crates).unwrap().to_owned(), text));
            }
        }
    }
    assert!(found.len() > 30, "found only {}", found.len());
    found
}

fn users(name: &str) -> Vec<PathBuf> {
    let sources = sources().into_iter();
    sources
        .filter(|(_, text)| text.contains(name))
        .map(|(path, _)| path)
        .collect()
}

#[test]
fn nothing_reads_the_clipboard_field_values_keys_or_the_whole_screen() {
    for name in [
        // Clipboard.
        "NSPasteboard",
        "Pasteboard",
        "pbpaste",
        "read_from_clipboard",
        // What a field contains. `AXValue` without a quote is the type of a position.
        "\"AXValue",
        "\"AXSelectedText",
        "\"AXNumberOfCharacters",
        "\"AXAttributedString",
        "\"AXStringForRange",
        "kAXValue",
        "kAXSelectedText",
        "parameterized_attribute",
        // Everything at once.
        "copy_attribute_names",
        "copy_multiple_attribute_values",
        "\"AXChildren",
        // Keys.
        "KeyboardEventKeycode",
        "keyboard_get_unicode_string",
        "IOHIDManager",
        "CGEventSourceKeyState",
        // Other ways to observe input.
        "addGlobalMonitor",
        "addLocalMonitor",
        "AXObserver",
        // Pixels, other than of a single window.
        "initWithDisplay",
        "WindowListCreateImage",
        "DisplayCreateImage",
        "SCStreamOutput",
    ] {
        assert_eq!(users(name), [] as [PathBuf; 0], "{name}");
    }
}

/// Playing a recording is for review only, so nothing in the app can use another one.
#[test]
fn nothing_sends_input_to_another_app() {
    for name in [
        "CGEventPost",
        "CGEvent::post",
        "post_to_pid",
        "post_to_psn",
        "new_mouse_event",
        "new_keyboard_event",
        "new_scroll_wheel_event",
        "CGEventCreate",
        "perform_action",
        "PerformAction",
        "set_attribute_value",
        "SetAttributeValue",
        "warp_mouse_cursor",
        "NSAppleScript",
        "osascript",
    ] {
        assert_eq!(users(name), [] as [PathBuf; 0], "{name}");
    }
}

#[test]
fn input_is_observed_in_one_place_and_only_once_recording_starts() {
    let mouse = Path::new("platform/src/mouse.rs");
    assert_eq!(users("tap_create"), [mouse]);
    // The mask is checked beside it. These are named only there, to show they are not in it.
    for key in ["CGEventType::Key", "CGEventType::FlagsChanged"] {
        assert_eq!(users(key), [mouse], "{key}");
    }
    // Made by the app only for a recording: a test of the app shows when that is.
    let mut makers = users("Observer::start(");
    makers.sort();
    let expected = ["app/src/system.rs", "platform/src/lib.rs"].map(PathBuf::from);
    assert_eq!(makers, expected);
}

#[test]
fn the_only_key_that_is_heard_of_is_a_registered_hot_key() {
    let shortcut = Path::new("platform/src/shortcut.rs");
    for name in ["RegisterEventHotKey", "InstallEventHandler"] {
        assert_eq!(users(name), [shortcut], "{name}");
    }
    // One event for each of two combinations, rather than raw keys.
    let source = &sources()
        .into_iter()
        .find(|(path, _)| path == shortcut)
        .unwrap()
        .1;
    assert_eq!(
        source
            .matches("EventTypeSpec {\n    class: u32::from")
            .count(),
        1
    );
    assert_eq!(source.matches("    kind: 5,").count(), 1);
    assert_eq!(
        source
            .matches(" RegisterEventHotKey(\n                    key.code(),")
            .count(),
        1
    );
}

#[test]
fn pixels_are_read_in_one_place_and_only_once_recording_starts() {
    let screenshot = Path::new("platform/src/screenshot.rs");
    for name in ["screen_capture_kit", "captureImage"] {
        assert_eq!(users(name), [screenshot], "{name}");
    }
    // Beside its own test, made by the app only for a recording.
    let mut makers = users("Camera::new(");
    makers.sort();
    let expected = ["app/src/system.rs", "platform/src/screenshot.rs"].map(PathBuf::from);
    assert_eq!(makers, expected);
}
