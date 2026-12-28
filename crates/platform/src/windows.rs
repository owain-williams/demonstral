//! The window list: identities, titles and positions, never pixels.

use demonstral_policy::App;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFNumber, CFString, CFType, CGRect};
use objc2_core_graphics::{
    CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption,
    kCGNullWindowID, kCGWindowAlpha, kCGWindowBounds, kCGWindowIsOnscreen, kCGWindowLayer,
    kCGWindowName, kCGWindowNumber, kCGWindowOwnerPID,
};

/// Smaller windows are invisible helpers, not something a user could mean to pick.
pub const SMALLEST: f64 = 40.0;

/// A window as the window server lists it.
#[derive(Clone, Debug)]
pub struct Window {
    pub id: u32,
    pub pid: i32,
    pub layer: i32,
    pub frame: CGRect,
    pub alpha: f64,
    /// False if it is minimised, hidden or on another desktop.
    pub is_on_screen: bool,
    /// Absent without the Screen Recording permission.
    pub title: Option<String>,
}

/// Windows now on screen, front to back.
pub fn on_screen_windows() -> Vec<Window> {
    list(CGWindowListOption::OptionOnScreenOnly)
}

/// Every window, in no particular order, including those that are not on screen.
pub fn all_windows() -> Vec<Window> {
    list(CGWindowListOption::OptionAll)
}

fn list(which: CGWindowListOption) -> Vec<Window> {
    let options = which | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, kCGNullWindowID) else {
        return Vec::new();
    };
    // SAFETY: the call is documented to return dictionaries with string keys.
    let list: &CFArray<CFDictionary<CFString, CFType>> = unsafe { list.cast_unchecked() };
    list.iter().filter_map(|info| window(&info)).collect()
}

fn window(info: &CFDictionary<CFString, CFType>) -> Option<Window> {
    let number = |key| info.get(key)?.downcast::<CFNumber>().ok();
    // SAFETY: these are constant strings, and `frame` outlives the call that fills it.
    unsafe {
        let bounds = info.get(kCGWindowBounds)?.downcast::<CFDictionary>().ok()?;
        let mut frame = CGRect::ZERO;
        if !CGRectMakeWithDictionaryRepresentation(Some(&bounds), &mut frame) {
            return None;
        }
        Some(Window {
            id: number(kCGWindowNumber)?.as_i64()?.try_into().ok()?,
            pid: number(kCGWindowOwnerPID)?.as_i32()?,
            layer: number(kCGWindowLayer)?.as_i32()?,
            alpha: number(kCGWindowAlpha)?.as_f64()?,
            // The key is left out of windows that are not on screen.
            is_on_screen: info
                .get(kCGWindowIsOnscreen)
                .and_then(|on_screen| on_screen.downcast::<CFBoolean>().ok())
                .is_some_and(|on_screen| on_screen.as_bool()),
            frame,
            title: info
                .get(kCGWindowName)
                .and_then(|title| title.downcast::<CFString>().ok())
                .map(|title| title.to_string()),
        })
    }
}

/// In global points, with the origin at the top left of the main display.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// An ordinary window of another app.
#[derive(Clone, Debug, PartialEq)]
pub struct AppWindow {
    pub id: u32,
    pub pid: i32,
    pub app: App,
    pub title: Option<String>,
    pub frame: Frame,
    pub is_on_screen: bool,
}

/// The ordinary windows of every other app. Leaves out Demonstral's own windows, menus and
/// panels, and windows whose app is not known. It does not apply the privacy exclusions:
/// ask `demonstral-policy` before offering one of these.
pub fn app_windows() -> Vec<AppWindow> {
    let own = std::process::id() as i32;
    autoreleasepool(|_| {
        // In no particular order.
        list(CGWindowListOption::OptionAll)
            .into_iter()
            .filter(|window| {
                window.pid != own
                    && window.layer == 0
                    && window.alpha > 0.0
                    && window.frame.size.width >= SMALLEST
                    && window.frame.size.height >= SMALLEST
            })
            .filter_map(|window| {
                Some(AppWindow {
                    id: window.id,
                    pid: window.pid,
                    app: app(window.pid)?,
                    title: window.title.filter(|title| !title.trim().is_empty()),
                    frame: Frame {
                        x: window.frame.origin.x,
                        y: window.frame.origin.y,
                        width: window.frame.size.width,
                        height: window.frame.size.height,
                    },
                    is_on_screen: window.is_on_screen,
                })
            })
            .collect()
    })
}

/// The title that a window has now, if it is on screen and has one. Asks only the window
/// server, which answers quickly.
pub fn window_title(id: u32, pid: i32) -> Option<String> {
    let windows = autoreleasepool(|_| on_screen_windows()).into_iter();
    windows
        .filter(|window| (window.id, window.pid) == (id, pid))
        .find_map(|window| window.title)
        .filter(|title| !title.trim().is_empty())
}

/// `None` for system processes and background helpers.
fn app(pid: i32) -> Option<App> {
    let running = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
    if running.activationPolicy() == NSApplicationActivationPolicy::Prohibited {
        return None;
    }
    Some(App {
        bundle_id: running.bundleIdentifier().map(|id| id.to_string()),
        name: running.localizedName()?.to_string(),
    })
}
