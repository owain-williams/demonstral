//! The user's preference about animations.

use objc2_app_kit::NSWorkspace;

/// Whether "Reduce motion" is on in System Settings now.
pub fn reduces_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}
