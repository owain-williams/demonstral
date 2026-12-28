//! An outline drawn around another app's window, to show which one is meant.

use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSBox, NSBoxType, NSColor, NSFloatingWindowLevel, NSScreen,
    NSTitlePosition, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::Frame;

const THICKNESS: f64 = 4.0;
const CORNER_RADIUS: f64 = 12.0;

/// Stays on screen until it is dropped. It is a transparent window of Demonstral's own
/// that ignores the mouse and never takes focus. It does not look at the window it
/// surrounds.
pub struct Outline(Retained<NSWindow>);

impl Outline {
    /// Draws an outline just outside `frame`, in an sRGB colour with components from 0 to
    /// 1. `None` when there is no display, or when not called on the main thread.
    pub fn new(frame: Frame, [red, green, blue]: [f64; 3]) -> Option<Self> {
        let main_thread = MainThreadMarker::new()?;
        // The first screen holds the origin of both coordinate systems.
        let main_screen = NSScreen::screens(main_thread).firstObject()?;
        let rect = outside(frame, main_screen.frame().size.height);

        // SAFETY: a plain initialiser. The window is ours alone, so closing it must not
        // release it a second time.
        let window = unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(main_thread),
                rect,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window
        };
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(false);
        window.setIgnoresMouseEvents(true);
        window.setLevel(NSFloatingWindowLevel);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::Transient | NSWindowCollectionBehavior::IgnoresCycle,
        );

        let border = NSBox::initWithFrame(
            NSBox::alloc(main_thread),
            NSRect::new(NSPoint::ZERO, rect.size),
        );
        border.setBoxType(NSBoxType::Custom);
        border.setTitlePosition(NSTitlePosition::NoTitle);
        border.setFillColor(&NSColor::clearColor());
        border.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            red, green, blue, 1.0,
        ));
        border.setBorderWidth(THICKNESS);
        border.setCornerRadius(CORNER_RADIUS);
        window.setContentView(Some(&border));
        window.orderFrontRegardless();
        Some(Self(window))
    }
}

impl Drop for Outline {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// The area around `frame`, in AppKit's coordinates: there the origin is the bottom left
/// of the main display and y increases upwards.
fn outside(frame: Frame, main_display_height: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(
            frame.x - THICKNESS,
            main_display_height - frame.y - frame.height - THICKNESS,
        ),
        NSSize::new(
            frame.width + 2.0 * THICKNESS,
            frame.height + 2.0 * THICKNESS,
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surrounds_the_window_on_any_display() {
        let frame = |x, y| Frame {
            x,
            y,
            width: 200.0,
            height: 100.0,
        };
        let origin = |frame| {
            let rect = outside(frame, 900.0);
            assert_eq!((rect.size.width, rect.size.height), (208.0, 108.0));
            (rect.origin.x, rect.origin.y)
        };
        assert_eq!(origin(frame(10.0, 50.0)), (6.0, 746.0));
        // Displays to the left of and above the main one.
        assert_eq!(origin(frame(-1000.0, -500.0)), (-1004.0, 1296.0));
    }
}
