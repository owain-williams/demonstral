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

/// Away from the main thread, where the guard runs, its answer can stay the same when another app
/// becomes active.
#[test]
fn nothing_asks_the_workspace_for_the_active_app() {
    assert_eq!(users("frontmostApplication()"), [] as [PathBuf; 0]);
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

/// Tests are in the same folders, but not in the app.
fn is_test(path: &Path) -> bool {
    let path = path.to_str().unwrap();
    path.ends_with("tests.rs") || path.contains("tests/")
}

/// The sources without their tests.
fn users_in_app(name: &str) -> Vec<PathBuf> {
    let sources = sources().into_iter().filter(|(path, _)| !is_test(path));
    sources
        .filter(|(_, text)| {
            let app = text.split("\n#[cfg(test)]\nmod tests {").next();
            app.unwrap().contains(name)
        })
        .map(|(path, _)| path)
        .collect()
}

/// Dependencies are checked by `crates/boundaries`, and the built app by `scripts/local-only`.
#[test]
fn nothing_connects_reports_updates_or_uploads() {
    // The list of what counts as networking names it without using it.
    let review = Path::new("boundaries/src/network.rs");
    for name in [
        // Connections.
        "std::net",
        "core::net",
        "net::",
        "TcpStream",
        "TcpListener",
        "UdpSocket",
        "UnixStream",
        "UnixDatagram",
        "getaddrinfo",
        "NSURLSession",
        "NSURLConnection",
        "NSURLRequest",
        "CFSocket",
        "CFStream",
        "WKWebView",
        // GPUI has no HTTP client unless it is given one.
        "http_client",
        "HttpClient",
        // Loading something by its URL, which can be anywhere.
        "SharedUri",
        "Resource::Uri",
        "contentsOfURL",
        "ContentsOfURL",
        // Other programs, which could connect.
        "process::Command",
        "Command::new",
        "NSTask",
        "launchApplication",
        "NSSharingService",
        // Telemetry and updates.
        "telemetry",
        "analytics",
        "sentry",
        "SUUpdater",
        "SPUUpdater",
        "http://",
        "https://",
    ] {
        let mut found = users_in_app(name);
        found.retain(|path| path != review);
        assert_eq!(found, [] as [PathBuf; 0], "{name}");
    }
}

/// Opening a URL hands it to another app, such as a browser.
#[test]
fn the_only_urls_that_are_opened_are_those_of_system_settings() {
    let setup = Path::new("app/src/setup.rs");
    for name in ["open_url", "openURL"] {
        let found = users_in_app(name);
        assert!(found.iter().all(|path| path == setup), "{name}: {found:?}");
    }
    let sources = sources();
    let text = |wanted: &Path| &sources.iter().find(|(path, _)| path == wanted).unwrap().1;
    let calls: Vec<_> = text(setup).matches("open_url(").collect();
    assert_eq!(calls.len(), 1);
    assert!(text(setup).contains("open_url(permission.settings_url())"));
    for permission in demonstral_platform::Permission::ALL {
        let url = permission.settings_url();
        assert!(url.starts_with("x-apple.systempreferences:"), "{url}");
    }
}

/// So that nothing captured or written by the user can get into a log. What these few lines say
/// is checked by a test of the app that searches its output.
#[test]
fn logs_are_written_in_two_places_only() {
    for name in [
        "eprintln!",
        "eprint!",
        "println!",
        "print!",
        "stderr",
        "stdout",
    ] {
        let mut found = users_in_app(name);
        found.sort();
        let expected = match name {
            // `eprintln!` contains `println!`.
            "eprintln!" | "println!" => ["app/src/diagnostics.rs", "app/src/main.rs"].as_slice(),
            _ => &[],
        };
        let expected: Vec<_> = expected.iter().map(PathBuf::from).collect();
        assert_eq!(found, expected, "{name}");
    }
    let main = Path::new("app/src/main.rs");
    let sources = sources();
    let main = &sources.iter().find(|(path, _)| path == main).unwrap().1;
    assert_eq!(main.matches("eprintln!").count(), 2);
    for name in [
        "dbg!",
        "NSLog",
        "os_log",
        "syslog",
        "tracing",
        // GPUI and other libraries log through this, which goes nowhere without a logger.
        "log::",
        "set_logger",
        "set_boxed_logger",
        "log_err",
    ] {
        assert_eq!(users_in_app(name), [] as [PathBuf; 0], "{name}");
    }
}
