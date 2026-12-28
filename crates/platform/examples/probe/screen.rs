//! The window list.

pub use demonstral_platform::{Window, on_screen_windows as windows};
use objc2_core_foundation::{CGPoint, CGRect};

fn contains(frame: CGRect, point: CGPoint) -> bool {
    let (x, y) = (point.x - frame.origin.x, point.y - frame.origin.y);
    x >= 0.0 && y >= 0.0 && x < frame.size.width && y < frame.size.height
}

/// The frontmost visible window at a point, of any app.
pub fn topmost(windows: &[Window], point: CGPoint) -> Option<&Window> {
    windows
        .iter()
        .find(|window| window.alpha > 0.0 && contains(window.frame, point))
}
