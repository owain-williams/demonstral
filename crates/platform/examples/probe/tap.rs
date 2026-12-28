//! Passive mouse observation with a listen-only event tap.

use std::{
    ffi::c_void,
    ptr::NonNull,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    thread,
};

use objc2_core_foundation::{
    CFMachPort, CFRunLoop, CGPoint, kCFRunLoopCommonModes, kCFRunLoopDefaultMode,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventMask, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
    CGEventTapProxy, CGEventType,
};

/// Everything the tap asks for. No keyboard event type, and no plain cursor movement.
pub const OBSERVED: [CGEventType; 7] = [
    CGEventType::LeftMouseDown,
    CGEventType::LeftMouseUp,
    CGEventType::LeftMouseDragged,
    CGEventType::RightMouseDown,
    CGEventType::RightMouseUp,
    CGEventType::RightMouseDragged,
    CGEventType::ScrollWheel,
];

const QUEUE: usize = 256;
/// Seconds between checks that macOS has not disabled the tap.
const CHECK: f64 = 0.25;

pub fn mask() -> CGEventMask {
    OBSERVED.iter().fold(0, |mask, kind| mask | 1 << kind.0)
}

#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub kind: CGEventType,
    /// In global points, with the origin at the top left of the main display.
    pub at: CGPoint,
    pub clicks: i64,
    /// Vertical and horizontal, in points.
    pub scroll: (i64, i64),
    /// The window the event itself claims to be over; 0 when it does not say.
    pub window: i64,
}

struct Shared {
    sender: SyncSender<Event>,
    dropped: AtomicU64,
    enabled: AtomicBool,
}

pub struct Tap {
    pub events: Receiver<Event>,
    shared: &'static Shared,
}

impl Tap {
    /// Events lost because the queue was full.
    pub fn dropped(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
    }

    /// False once macOS has disabled the tap, which it may do without sending an event.
    pub fn is_enabled(&self) -> bool {
        self.shared.enabled.load(Ordering::Relaxed)
    }
}

/// Copies a few numbers into the queue and returns. Anything slower would delay the
/// callback, and macOS disables taps that are slow.
unsafe extern "C-unwind" fn received(
    _: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    shared: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: `shared` is the leaked reference passed to `tap_create`.
    let shared = unsafe { &*shared.cast::<Shared>() };
    let disabled = matches!(
        kind,
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
    );
    // The event is not dependable when macOS is only reporting that it disabled the tap.
    let source = if disabled {
        None
    } else {
        Some(unsafe { event.as_ref() })
    };
    let field = |field| source.map_or(0, |e| CGEvent::integer_value_field(Some(e), field));
    let event_copy = Event {
        kind,
        at: source.map_or(CGPoint::ZERO, |e| CGEvent::location(Some(e))),
        clicks: field(CGEventField::MouseEventClickState),
        scroll: (
            field(CGEventField::ScrollWheelEventPointDeltaAxis1),
            field(CGEventField::ScrollWheelEventPointDeltaAxis2),
        ),
        window: field(CGEventField::MouseEventWindowUnderMousePointer),
    };
    if shared.sender.try_send(event_copy).is_err() {
        shared.dropped.fetch_add(1, Ordering::Relaxed);
    }
    event.as_ptr()
}

/// Starts the tap on its own thread, or says why it cannot receive events.
///
/// Without permission macOS still returns a tap, but a disabled one, so creating it
/// proves nothing.
pub fn start() -> Result<Tap, &'static str> {
    let (sender, events) = sync_channel(QUEUE);
    let shared: &'static Shared = Box::leak(Box::new(Shared {
        sender,
        dropped: AtomicU64::new(0),
        enabled: AtomicBool::new(true),
    }));
    let (ready, is_ready) = sync_channel(1);
    thread::spawn(move || {
        // SAFETY: `shared` is never freed, and the callback matches the expected type.
        let tap = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::TailAppendEventTap,
                CGEventTapOptions::ListenOnly,
                mask(),
                Some(received),
                (shared as *const Shared).cast_mut().cast(),
            )
        };
        let source = CFMachPort::new_run_loop_source(None, tap.as_deref(), 0);
        let (Some(tap), Some(source), Some(run_loop)) = (tap, source, CFRunLoop::current()) else {
            let _ = ready.send(Err("macOS did not create the event tap"));
            return;
        };
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        if !CGEvent::tap_is_enabled(&tap) {
            let _ = ready.send(Err("macOS created the event tap but left it disabled"));
            return;
        }
        let _ = ready.send(Ok(()));
        while CGEvent::tap_is_enabled(&tap) {
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, CHECK, false);
        }
        shared.enabled.store(false, Ordering::Relaxed);
    });
    is_ready
        .recv()
        .unwrap_or(Err("the event tap thread stopped"))?;
    Ok(Tap { events, shared })
}
