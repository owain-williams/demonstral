//! The keyboard and the recorder panel, which takes it without activating Demonstral.

use objc2::{ClassType, MainThreadMarker, runtime::NSObjectProtocol};
use objc2_app_kit::{NSApplication, NSPanel};

/// Gives the keyboard back to the app that is active, if a panel of this app has it. macOS has no
/// call for that, but does it when the panel leaves the screen, so it leaves and returns at once.
/// Does nothing away from the main thread.
pub fn leave_panel() {
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let window = NSApplication::sharedApplication(main_thread).keyWindow();
    if let Some(panel) = window.filter(|window| window.isKindOfClass(NSPanel::class())) {
        panel.orderOut(None);
        panel.orderFrontRegardless();
    }
}
