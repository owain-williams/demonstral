//! Developer probe for the macOS capture trial. See `docs/capture-trial.md`.
//!
//! It only looks at the Demonstral fixture app, prints what it finds and saves nothing.
//! It is a Cargo example, so it is never part of `Demonstral.app`.

mod ax;
mod screen;
mod tap;

use std::{
    collections::HashSet,
    process::ExitCode,
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

use ax::{Attribute, Element, Secure};
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_application_services::AXIsProcessTrusted;
use objc2_core_foundation::{CFRunLoop, CGPoint, CGRect, kCFRunLoopDefaultMode};
use objc2_core_graphics::{
    CGEventType, CGPreflightListenEventAccess, CGPreflightScreenCaptureAccess,
};
use objc2_foundation::NSString;
use screen::{Failure, Window};
use tap::{Event, Tap};

const FIXTURE: &str = "io.github.owain-williams.demonstral.fixture";
const USAGE: &str = "usage: probe [WINDOW_TITLE_OR_ID] [--seconds N]
Without a window, lists the fixture's windows. Start the fixture with ./scripts/fixture.";
const POLL: Duration = Duration::from_millis(250);

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    safe fn IsSecureEventInputEnabled() -> u8;
}

/// Read without asking for anything: none of these calls shows a prompt.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Permissions {
    accessibility: bool,
    screen: bool,
    input: bool,
}

impl Permissions {
    fn read() -> Self {
        Self {
            // SAFETY: takes no arguments and has no preconditions.
            accessibility: unsafe { AXIsProcessTrusted() },
            screen: CGPreflightScreenCaptureAccess(),
            input: CGPreflightListenEventAccess(),
        }
    }

    fn print(self) {
        println!("Permissions (System Settings > Privacy & Security)");
        for (granted, name, used_for) in [
            (
                self.accessibility,
                "Accessibility",
                "target role and label, secure fields, menu and sheet ownership",
            ),
            (
                self.screen,
                "Screen Recording",
                "window titles and screenshots",
            ),
            (self.input, "Input Monitoring", "mouse events"),
        ] {
            let state = if granted { "granted" } else { "MISSING" };
            println!("  {name:<17} {state}  {used_for}");
        }
        if !(self.accessibility && self.screen && self.input) {
            println!(
                "  Checks that need a missing permission are skipped; nothing else is tried instead."
            );
            println!(
                "  macOS assigns these permissions to the app that started the probe, such as your terminal."
            );
        }
    }

    fn lost_since(self, before: Self) -> bool {
        (before.accessibility && !self.accessibility)
            || (before.screen && !self.screen)
            || (before.input && !self.input)
    }
}

struct Arguments {
    window: Option<String>,
    seconds: u64,
}

fn arguments(mut given: impl Iterator<Item = String>) -> Option<Arguments> {
    let mut parsed = Arguments {
        window: None,
        seconds: 60,
    };
    while let Some(argument) = given.next() {
        match argument.as_str() {
            "--seconds" => parsed.seconds = given.next()?.parse().ok()?,
            option if option.starts_with('-') => return None,
            _ if parsed.window.is_some() => return None,
            _ => parsed.window = Some(argument),
        }
    }
    Some(parsed)
}

fn main() -> ExitCode {
    let Some(arguments) = arguments(std::env::args().skip(1)) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("probe: {problem}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: &Arguments) -> Result<(), String> {
    let permissions = Permissions::read();
    permissions.print();
    println!("System secure input: {}", on_off(secure_input()));

    let running =
        NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(FIXTURE));
    let pid = match running.len() {
        1 => running.objectAtIndex(0).processIdentifier(),
        0 => return Err("the fixture is not running; start it with ./scripts/fixture".into()),
        _ => return Err("more than one fixture is running; quit all but one".into()),
    };
    let windows = own_windows(pid);
    let Some(wanted) = &arguments.window else {
        println!("\nFixture windows");
        for window in windows.iter().filter(|window| window.layer == 0) {
            let title = window
                .title
                .as_deref()
                .unwrap_or("(title needs Screen Recording)");
            println!("  {:<7} {title}  {}", window.id, rect(window.frame));
        }
        println!("\n{USAGE}");
        return Ok(());
    };
    let mut matching = windows.iter().filter(|window| {
        window.layer == 0
            && (window.title.as_ref() == Some(wanted) || window.id.to_string() == *wanted)
    });
    let selected = matching
        .next()
        .ok_or("no fixture window on screen has that title or ID; run without one to list them")?;
    if matching.next().is_some() {
        return Err("several windows match; use an ID".into());
    }
    println!(
        "\nSelected window {}  {}",
        selected.id,
        rect(selected.frame)
    );

    Probe::new(pid, selected.clone(), permissions).observe(Duration::from_secs(arguments.seconds))
}

struct Probe {
    pid: i32,
    selected: Window,
    permissions: Permissions,
    /// Present only with the Accessibility permission.
    application: Option<Element>,
    /// The selected window as Accessibility knows it, if it was identified for certain.
    window: Option<Element>,
    /// Where the current press began, if it was in the selected window.
    pressed: Option<CGPoint>,
    drags: usize,
    ignored: usize,
}

impl Probe {
    fn new(pid: i32, selected: Window, permissions: Permissions) -> Self {
        let application = permissions.accessibility.then(|| Element::application(pid));
        let window = application
            .as_ref()
            .and_then(|application| application.window_with_frame(selected.frame));
        Self {
            pid,
            selected,
            permissions,
            application,
            window,
            pressed: None,
            drags: 0,
            ignored: 0,
        }
    }

    fn observe(mut self, time: Duration) -> Result<(), String> {
        self.screenshot("selected window", self.selected.id)?;

        let (send, notifications) = channel();
        let observer = self
            .application
            .as_ref()
            .map(|application| ax::observe(self.pid, application, send));
        match (&observer, &self.window) {
            (None, _) => println!("Accessibility: not run, permission missing"),
            (Some(Err(error)), _) => println!("Accessibility: observer failed, error {}", error.0),
            (Some(Ok((_, refused))), window) => {
                let state = if window.is_some() {
                    "identified"
                } else {
                    "NOT identified, so ownership is unknown"
                };
                println!(
                    "Accessibility: selected window {state}; refused notifications: {refused:?}"
                );
            }
        }

        // Without a tap the other checks still run, and the probe ends with an error.
        let tap = tap::start();
        match &tap {
            Ok(_) => println!(
                "Mouse events: listen-only tap enabled, mask {:#x}",
                tap::mask()
            ),
            Err(problem) => println!("Mouse events: unavailable, {problem}"),
        }
        println!(
            "\nUse the selected window for {} seconds. Control-C stops.",
            time.as_secs()
        );
        self.watch(tap.as_ref().ok(), &notifications, time)?;
        let tap = tap.map_err(|problem| format!("finished without mouse events: {problem}"))?;
        println!(
            "\nFinished. Mouse events outside the selected window, ignored: {}. Dropped: {}.",
            self.ignored,
            tap.dropped()
        );
        Ok(())
    }

    fn watch(
        &mut self,
        tap: Option<&Tap>,
        notifications: &Receiver<String>,
        time: Duration,
    ) -> Result<(), String> {
        let end = Instant::now() + time;
        let mut known: HashSet<u32> = own_windows(self.pid).iter().map(|w| w.id).collect();
        let mut active = "";
        let mut secure = secure_input();
        let mut next_poll = Instant::now();
        while Instant::now() < end {
            // Delivers accessibility notifications and keeps the frontmost app current.
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.02, false);
            for name in notifications.try_iter() {
                println!("notification {name}");
                if name == "AXFocusedUIElementChanged" {
                    self.focus();
                }
            }
            for event in tap.iter().flat_map(|tap| tap.events.try_iter()) {
                self.event(event)?;
            }
            if Instant::now() < next_poll {
                continue;
            }
            next_poll = Instant::now() + POLL;

            if Permissions::read().lost_since(self.permissions) {
                Permissions::read().print();
                return Err("a permission was withdrawn; stopped".into());
            }
            // The checks above can lag behind, so believe the APIs themselves too.
            if self.application.as_ref().is_some_and(Element::is_refused) {
                return Err("macOS refused Accessibility, so it was withdrawn; stopped".into());
            }
            if tap.is_some_and(|tap| !tap.is_enabled()) {
                return Err("macOS disabled the event tap; stopped".into());
            }
            if secure_input() != secure {
                secure = !secure;
                println!("system secure input {}", on_off(secure));
            }
            let now = self.active_window();
            if now != active {
                active = now;
                println!("active window: {active}");
            }
            let windows = own_windows(self.pid);
            if !windows.iter().any(|window| window.id == self.selected.id) {
                return Err("the selected window closed or left the screen; stopped".into());
            }
            for window in &windows {
                if known.insert(window.id) {
                    self.appeared(window)?;
                }
            }
            known.retain(|id| windows.iter().any(|window| window.id == *id));
        }
        Ok(())
    }

    /// Never names another app or window.
    fn active_window(&self) -> &'static str {
        let front = NSWorkspace::sharedWorkspace().frontmostApplication();
        if front.is_none_or(|front| front.processIdentifier() != self.pid) {
            return "another app, or none";
        }
        let focused = self
            .application
            .as_ref()
            .and_then(|application| application.element(Attribute::FocusedWindow).ok());
        match (focused, &self.window) {
            (Some(focused), Some(window)) if focused == *window => "the selected window",
            (Some(_), Some(_)) => "another window or sheet of the fixture",
            _ => "in the fixture, window undetermined",
        }
    }

    fn focus(&self) {
        let focused = self
            .application
            .as_ref()
            .and_then(|application| application.element(Attribute::FocusedElement).ok());
        let Some(focused) = focused else {
            return println!("  focus: undetermined");
        };
        if focused.window() != self.window || self.window.is_none() {
            return println!("  focus: outside the selected window, or undetermined");
        }
        match focused.secure() {
            Secure::Yes => println!("  focus: secure field, details withheld"),
            Secure::Unknown => println!("  focus: secure-field check failed, details withheld"),
            Secure::No => println!("  focus: {}", describe(&focused)),
        }
    }

    /// Reports a new window of the fixture, and whether it is tied to the selected window.
    fn appeared(&self, window: &Window) -> Result<(), String> {
        println!(
            "window {} appeared, layer {}, {}",
            window.id,
            window.layer,
            rect(window.frame)
        );
        let centre = CGPoint {
            x: window.frame.origin.x + window.frame.size.width / 2.0,
            y: window.frame.origin.y + window.frame.size.height / 2.0,
        };
        // The hit test only speaks for this window if nothing covers its centre.
        let uncovered =
            screen::topmost(&screen::windows(), centre).map(|top| top.id) == Some(window.id);
        let owner = self
            .application
            .as_ref()
            .filter(|_| uncovered)
            .and_then(|application| application.at(centre).ok())
            .and_then(|element| element.window());
        match (owner, &self.window) {
            (Some(owner), Some(selected)) if owner == *selected => {
                println!("  tied to the selected window");
                // Focusing a secure field can open a popup that reveals what it offers.
                if may_capture_new_window(secure_input(), self.focused_secure()) {
                    self.screenshot("tied window", window.id)?;
                } else {
                    println!("  screenshot withheld: a secure field may have focus");
                }
            }
            (Some(_), Some(_)) => println!("  not tied to the selected window; not captured"),
            _ => println!("  ownership undetermined; not captured"),
        }
        Ok(())
    }

    /// `Unknown` when the focused element cannot be read.
    fn focused_secure(&self) -> Secure {
        self.application
            .as_ref()
            .and_then(|application| application.element(Attribute::FocusedElement).ok())
            .map_or(Secure::Unknown, |focused| focused.secure())
    }

    fn event(&mut self, event: Event) -> Result<(), String> {
        if matches!(
            event.kind,
            CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
        ) {
            return Err("macOS disabled the event tap, so events may be missing; stopped".into());
        }
        let is_release = matches!(
            event.kind,
            CGEventType::LeftMouseUp | CGEventType::RightMouseUp
        );
        let is_drag = matches!(
            event.kind,
            CGEventType::LeftMouseDragged | CGEventType::RightMouseDragged
        );
        if is_drag || is_release {
            // Belongs to wherever the press began, even if the cursor has left the window.
            let Some(start) = self.pressed else {
                self.ignored += 1;
                return Ok(());
            };
            if is_drag {
                self.drags += 1;
                return Ok(());
            }
            self.pressed = None;
            println!(
                "mouse up {}, {} drag events since {}",
                self.relative(event.at),
                std::mem::take(&mut self.drags),
                self.relative(start)
            );
            return Ok(());
        }

        let windows = screen::windows();
        let top = screen::topmost(&windows, event.at).map(|window| window.id);
        if top != Some(self.selected.id) {
            self.ignored += 1;
            return Ok(());
        }
        // The window can move after it was selected.
        if let Some(window) = windows.iter().find(|window| window.id == self.selected.id) {
            self.selected.frame = window.frame;
        }
        let at = self.relative(event.at);
        if event.kind == CGEventType::ScrollWheel {
            println!(
                "scroll {at}, vertical {} horizontal {}",
                event.scroll.0, event.scroll.1
            );
            return Ok(());
        }
        self.pressed = Some(event.at);
        self.drags = 0;
        let button = if event.kind == CGEventType::RightMouseDown {
            "right"
        } else {
            "left"
        };
        println!(
            "mouse down {at}, {button}, click count {}, window in event {}",
            event.clicks,
            if event.window == i64::from(self.selected.id) {
                "agrees"
            } else {
                "DIFFERS or absent"
            }
        );
        if self.target(event.at) {
            self.screenshot("selected window", self.selected.id)?;
        }
        Ok(())
    }

    /// Prints the control at a point. Returns whether a screenshot is acceptable.
    fn target(&self, point: CGPoint) -> bool {
        let Some(application) = &self.application else {
            println!(
                "  target: not run, Accessibility missing; no screenshot, as secure fields cannot be ruled out"
            );
            return false;
        };
        let element = match application.at(point) {
            Ok(element) => element,
            Err(error) => {
                println!("  target: unavailable, error {}; coordinates only", error.0);
                return false;
            }
        };
        match element.secure() {
            Secure::Yes => println!("  target: secure field, details and screenshot withheld"),
            Secure::Unknown => {
                println!("  target: secure-field check failed, details and screenshot withheld")
            }
            Secure::No if self.window.is_none() || element.window() != self.window => {
                println!(
                    "  target: window ownership undetermined, details and screenshot withheld"
                );
            }
            Secure::No => {
                println!("  target: {}", describe(&element));
                return true;
            }
        }
        false
    }

    /// Fails only when macOS refuses for lack of permission, which must stop the probe.
    fn screenshot(&self, what: &str, id: u32) -> Result<(), String> {
        if !self.permissions.screen {
            println!("Screenshot of {what}: not run, Screen Recording missing");
            return Ok(());
        }
        let started = Instant::now();
        match screen::capture(id) {
            Ok(shot) => println!(
                "Screenshot of {what}: {}x{} pixels at scale {}, showing {}, took {} ms",
                shot.width,
                shot.height,
                shot.scale,
                rect(shot.frame),
                started.elapsed().as_millis()
            ),
            Err(Failure::Refused) => {
                return Err("macOS refused Screen Recording, so it was withdrawn; stopped".into());
            }
            Err(Failure::Other(error)) => {
                println!("Screenshot of {what}: unavailable, {error}");
            }
        }
        Ok(())
    }

    fn relative(&self, point: CGPoint) -> String {
        let origin = self.selected.frame.origin;
        format!(
            "at window point ({:.0}, {:.0})",
            point.x - origin.x,
            point.y - origin.y
        )
    }
}

/// A new window may be a secure field's popup, so anything uncertain rules it out.
fn may_capture_new_window(secure_input: bool, focused: Secure) -> bool {
    !secure_input && focused == Secure::No
}

fn describe(element: &Element) -> String {
    let role = element
        .text(Attribute::Role)
        .unwrap_or_else(|_| "unavailable".into());
    let label = [Attribute::Title, Attribute::Description]
        .into_iter()
        .find_map(|attribute| {
            let text = element
                .text(attribute)
                .ok()
                .filter(|text| !text.is_empty())?;
            Some(format!("{text:?} from {}", attribute.name()))
        })
        .unwrap_or_else(|| "none".into());
    let bounds = element.frame().map_or_else(|| "unavailable".into(), rect);
    format!("role {role}, label {label}, bounds {bounds}")
}

fn own_windows(pid: i32) -> Vec<Window> {
    let mut windows = screen::windows();
    windows.retain(|window| window.pid == pid);
    windows
}

fn secure_input() -> bool {
    IsSecureEventInputEnabled() != 0
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn rect(rect: CGRect) -> String {
    format!(
        "{:.0}x{:.0} points at ({:.0}, {:.0})",
        rect.size.width, rect.size.height, rect.origin.x, rect.origin.y
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observes_no_keyboard_events() {
        for keyboard in [
            CGEventType::KeyDown,
            CGEventType::KeyUp,
            CGEventType::FlagsChanged,
        ] {
            assert_eq!(tap::mask() & (1 << keyboard.0), 0, "{keyboard:?}");
        }
    }

    #[test]
    fn reads_no_field_contents() {
        for attribute in Attribute::ALL {
            let name = attribute.name();
            assert!(
                !name.contains("Value") && !name.contains("Selected"),
                "{name}"
            );
        }
    }

    #[test]
    fn withholds_new_windows_unless_focus_is_known_to_be_safe() {
        assert!(may_capture_new_window(false, Secure::No));
        assert!(!may_capture_new_window(true, Secure::No));
        assert!(!may_capture_new_window(false, Secure::Yes));
        assert!(!may_capture_new_window(false, Secure::Unknown));
    }

    #[test]
    fn parses_arguments() {
        let parse = |given: &[&str]| arguments(given.iter().map(|text| text.to_string()));
        let parsed = parse(&["Fixture Controls", "--seconds", "5"]).unwrap();
        assert_eq!(parsed.window.as_deref(), Some("Fixture Controls"));
        assert_eq!(parsed.seconds, 5);
        assert!(parse(&["--seconds"]).is_none());
        assert!(parse(&["one", "two"]).is_none());
        assert!(parse(&["--help"]).is_none());
    }
}
