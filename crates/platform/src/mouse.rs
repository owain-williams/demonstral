//! Watches for clicks with a passive, listen-only event tap, for as long as a recording
//! lasts.
//!
//! The callback only copies numbers into a bounded queue. A second thread takes them out and
//! looks up what was clicked.

use std::{
    cell::Cell,
    ffi::c_void,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

use demonstral_engine::IncompleteCause;
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, CGPoint, kCFRunLoopCommonModes,
    kCFRunLoopDefaultMode,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventMask, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};

use crate::{Found, Guard};

/// Everything the tap asks for: the main mouse button, and movement while it is held, which
/// tells a drag from a click. No keyboard event type.
const OBSERVED: [CGEventType; 3] = [
    CGEventType::LeftMouseDown,
    CGEventType::LeftMouseUp,
    CGEventType::LeftMouseDragged,
];

/// Presses and releases that may wait for a lookup. Beyond this, more are dropped.
const QUEUE: usize = 256;
/// How often each thread looks up from waiting.
const WAKE: Duration = Duration::from_millis(100);
/// Movement in points that turns a click into a drag.
const DRAG: f64 = 4.0;

fn mask() -> CGEventMask {
    OBSERVED.iter().fold(0, |mask, kind| mask | 1 << kind.0)
}

/// Something the user did, or that was missed.
pub enum Input<'a> {
    /// The main button was pressed, somewhere on screen.
    Down {
        at: Instant,
        /// Finds out what was pressed. Can take a moment. Call it only if this may be
        /// observed.
        look: &'a mut dyn FnMut() -> Found,
    },
    /// The button was released. `is_click` is false after a drag.
    Up { is_click: bool },
    /// Clicks between these times may be missing.
    Missed {
        from: Instant,
        until: Instant,
        cause: IncompleteCause,
    },
}

/// Receives input in order, on a thread of its own.
pub type Handler = Box<dyn FnMut(Input) + Send>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Press {
    Down {
        at: Instant,
        point: CGPoint,
        /// The window that macOS says receives the press, if it says so.
        window: Option<u32>,
    },
    Up {
        is_click: bool,
    },
}

/// A stretch of time that the callback can extend without waiting for anyone.
struct Span {
    base: Instant,
    /// Nanoseconds since `base`. `from` is `u64::MAX` when the span is empty.
    from: AtomicU64,
    until: AtomicU64,
}

impl Span {
    fn new(base: Instant) -> Self {
        Self {
            base,
            from: AtomicU64::new(u64::MAX),
            until: AtomicU64::new(0),
        }
    }

    fn include(&self, at: Instant) {
        let since = at.saturating_duration_since(self.base).as_nanos() as u64;
        self.until.fetch_max(since, Ordering::SeqCst);
        self.from.fetch_min(since, Ordering::SeqCst);
    }

    /// Empties it.
    fn take(&self) -> Option<(Instant, Instant)> {
        let from = self.from.swap(u64::MAX, Ordering::SeqCst);
        if from == u64::MAX {
            return None;
        }
        let until = self.until.swap(0, Ordering::SeqCst).max(from);
        let at = |since| self.base + Duration::from_nanos(since);
        Some((at(from), at(until)))
    }
}

/// What the two threads and the owner share.
struct Shared {
    is_stopped: AtomicBool,
    /// Whether macOS delivers events, as far as is known.
    is_working: AtomicBool,
    /// When presses were dropped because the queue was full.
    overflow: Span,
    /// When macOS delivered nothing.
    outage: Span,
}

impl Shared {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            is_stopped: AtomicBool::new(false),
            is_working: AtomicBool::new(true),
            overflow: Span::new(now),
            outage: Span::new(now),
        }
    }

    fn is_stopped(&self) -> bool {
        self.is_stopped.load(Ordering::SeqCst)
    }
}

/// What the callback uses. It stays on the thread of the tap.
struct Callback {
    shared: Arc<Shared>,
    queue: SyncSender<Press>,
    /// Where the button went down, while it is down and has not moved far.
    pressed: Cell<Option<CGPoint>>,
}

impl Callback {
    fn send(&self, press: Press, now: Instant) {
        if self.queue.try_send(press).is_err() {
            self.shared.overflow.include(now);
        }
    }

    fn down(&self, point: CGPoint, window: Option<u32>, now: Instant) {
        self.pressed.set(Some(point));
        let at = now;
        self.send(Press::Down { at, point, window }, now);
    }

    fn moved(&self, to: CGPoint) {
        if let Some(from) = self.pressed.get()
            && (to.x - from.x).hypot(to.y - from.y) >= DRAG
        {
            self.pressed.set(None);
        }
    }

    fn up(&self, point: CGPoint, now: Instant) {
        self.moved(point);
        let is_click = self.pressed.take().is_some();
        self.send(Press::Up { is_click }, now);
    }
}

/// Takes no lock, looks nothing up and writes nothing to disk. Anything slow would delay
/// every app's input, and macOS disables taps that are slow.
unsafe extern "C-unwind" fn received(
    _: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    callback: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: this is the pointer given to `tap_create`, which outlives the tap.
    let callback = unsafe { &*callback.cast::<Callback>() };
    let is_disabled = matches!(
        kind,
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
    );
    // The thread of the tap notices by itself that it is disabled.
    if !is_disabled && !callback.shared.is_stopped() {
        let now = Instant::now();
        // SAFETY: macOS passes a valid event for every other type.
        let source = Some(unsafe { event.as_ref() });
        let point = CGEvent::location(source);
        match kind {
            // This opens a context menu, so it is not a click.
            CGEventType::LeftMouseDown
                if CGEvent::flags(source).contains(CGEventFlags::MaskControl) => {}
            CGEventType::LeftMouseDown => {
                let field = CGEventField::MouseEventWindowUnderMousePointerThatCanHandleThisEvent;
                let window = u32::try_from(CGEvent::integer_value_field(source, field));
                callback.down(point, window.ok().filter(|id| *id != 0), now);
            }
            CGEventType::LeftMouseDragged => callback.moved(point),
            CGEventType::LeftMouseUp => callback.up(point, now),
            _ => {}
        }
    }
    event.as_ptr()
}

/// A tap on the current thread's run loop.
struct Tap {
    port: CFRetained<CFMachPort>,
    source: CFRetained<CFRunLoopSource>,
    run_loop: CFRetained<CFRunLoop>,
}

impl Tap {
    /// Without permission macOS still returns a tap, but a disabled one. That is no use, so
    /// this returns `None` then.
    ///
    /// # Safety
    ///
    /// `callback` must outlive the tap.
    unsafe fn create(callback: &Callback) -> Option<Self> {
        // SAFETY: `received` expects a `Callback`, and the caller keeps it alive.
        let port = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::TailAppendEventTap,
                CGEventTapOptions::ListenOnly,
                mask(),
                Some(received),
                (callback as *const Callback).cast_mut().cast(),
            )
        }?;
        let source = CFMachPort::new_run_loop_source(None, Some(&port), 0);
        let (Some(source), Some(run_loop)) = (source, CFRunLoop::current()) else {
            port.invalidate();
            return None;
        };
        // SAFETY: the mode is a constant.
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        let tap = Self {
            port,
            source,
            run_loop,
        };
        tap.is_enabled().then_some(tap)
    }

    fn is_enabled(&self) -> bool {
        CGEvent::tap_is_enabled(&self.port)
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: the mode is a constant.
        self.run_loop
            .remove_source(Some(&self.source), unsafe { kCFRunLoopCommonModes });
        self.port.invalidate();
    }
}

/// Observes until told to stop. If macOS disables the tap, keeps trying to make another.
fn tap(callback: &Callback) {
    let shared = &callback.shared;
    let mut last_working = Instant::now();
    while !shared.is_stopped() {
        // SAFETY: the tap is dropped before this function returns.
        let tap = unsafe { Tap::create(callback) };
        let now = Instant::now();
        if !shared.is_working.swap(tap.is_some(), Ordering::SeqCst) || tap.is_none() {
            shared.outage.include(last_working);
            shared.outage.include(now);
        }
        last_working = now;
        let Some(tap) = tap else {
            thread::sleep(WAKE);
            continue;
        };
        while !shared.is_stopped() {
            // SAFETY: the mode is a constant.
            let mode = unsafe { kCFRunLoopDefaultMode };
            CFRunLoop::run_in_mode(mode, WAKE.as_secs_f64(), false);
            if !tap.is_enabled() {
                // The end of a press may be missing.
                callback.pressed.set(None);
                shared.is_working.store(false, Ordering::SeqCst);
                shared.outage.include(last_working);
                shared.outage.include(Instant::now());
                break;
            }
            last_working = Instant::now();
        }
    }
}

/// Passes on what the callback queued, until the tap has stopped.
fn work(
    shared: &Shared,
    queue: &Receiver<Press>,
    mut look: impl FnMut(CGPoint, Option<u32>) -> Found,
    mut handler: impl FnMut(Input),
) {
    loop {
        let next = queue.recv_timeout(WAKE);
        // Comes before the press, because what was dropped may be the other half of a click.
        for (span, cause) in [
            (&shared.overflow, IncompleteCause::QueueFull),
            (&shared.outage, IncompleteCause::ObserverStopped),
        ] {
            if let Some((from, until)) = span.take() {
                handler(Input::Missed { from, until, cause });
            }
        }
        if shared.is_stopped() {
            return;
        }
        match next {
            Ok(Press::Down { at, point, window }) => handler(Input::Down {
                at,
                look: &mut || look(point, window),
            }),
            Ok(Press::Up { is_click }) => handler(Input::Up { is_click }),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Observes clicks until it is dropped. Create it only once the user has started recording.
pub struct Observer(Arc<Shared>);

impl Observer {
    /// Looks up clicks in one window. `handler` decides whether each may be looked at.
    pub fn start(id: u32, pid: i32, mut handler: Handler) -> Self {
        let shared = Arc::new(Shared::new());
        let (sender, queue) = sync_channel(QUEUE);
        let callback_shared = shared.clone();
        thread::spawn(move || {
            tap(&Callback {
                shared: callback_shared,
                queue: sender,
                pressed: Cell::new(None),
            });
        });
        let worker_shared = shared.clone();
        thread::spawn(move || {
            let mut guard = Guard::new(id, pid);
            work(
                &worker_shared,
                &queue,
                |point, window| autoreleasepool(|_| guard.look(point, window)),
                &mut handler,
            );
        });
        Self(shared)
    }

    /// Reports whether macOS delivers mouse events, also after the observer is dropped.
    pub fn status(&self) -> impl Fn() -> bool + Send + 'static {
        let shared = self.0.clone();
        move || shared.is_working.load(Ordering::SeqCst)
    }
}

impl Drop for Observer {
    /// Nothing is passed on from here on. The tap itself is gone a moment later.
    fn drop(&mut self) {
        self.0.is_stopped.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observes_the_main_mouse_button_and_nothing_else() {
        let bit = |kind: CGEventType| 1_u64 << kind.0;
        for kind in [
            CGEventType::KeyDown,
            CGEventType::KeyUp,
            CGEventType::FlagsChanged,
            CGEventType::MouseMoved,
        ] {
            assert_eq!(mask() & bit(kind), 0, "{kind:?}");
        }
        assert_eq!(
            mask(),
            bit(CGEventType::LeftMouseDown)
                | bit(CGEventType::LeftMouseUp)
                | bit(CGEventType::LeftMouseDragged)
        );
    }

    fn callback(size: usize) -> (Callback, Receiver<Press>) {
        let (queue, receiver) = sync_channel(size);
        let callback = Callback {
            shared: Arc::new(Shared::new()),
            queue,
            pressed: Cell::new(None),
        };
        (callback, receiver)
    }

    const fn point(x: f64, y: f64) -> CGPoint {
        CGPoint { x, y }
    }

    #[test]
    fn a_press_that_moves_four_points_is_not_a_click() {
        let (callback, queue) = callback(10);
        let start = point(-50.0, 10.0);
        for (path, expected) in [
            (vec![], true),
            (vec![point(-47.0, 12.0)], true),
            (vec![point(-46.0, 10.0)], false),
            // Back where it began.
            (vec![point(0.0, 10.0), start], false),
        ] {
            callback.down(start, Some(3), Instant::now());
            let end = path.last().copied().unwrap_or(start);
            for to in path {
                callback.moved(to);
            }
            callback.up(end, Instant::now());
            assert!(matches!(queue.recv(), Ok(Press::Down { .. })));
            assert_eq!(
                queue.recv(),
                Ok(Press::Up { is_click: expected }),
                "{end:?}"
            );
        }
        // Released without a press that was seen.
        callback.up(start, Instant::now());
        assert_eq!(queue.recv(), Ok(Press::Up { is_click: false }));
    }

    /// Runs the worker until the queue is empty and closed.
    fn drain(shared: &Shared, queue: &Receiver<Press>) -> Vec<&'static str> {
        let mut seen = Vec::new();
        work(
            shared,
            queue,
            |_, _| Found::Elsewhere,
            |input| {
                seen.push(match input {
                    Input::Down { .. } => "down",
                    Input::Up { is_click: true } => "click",
                    Input::Up { is_click: false } => "drag",
                    Input::Missed {
                        from,
                        until,
                        cause: IncompleteCause::QueueFull,
                    } if from <= until => "overflow",
                    Input::Missed { .. } => "outage",
                });
            },
        );
        seen
    }

    #[test]
    fn an_overflow_is_reported_before_anything_that_came_after_it() {
        let (callback, queue) = callback(1);
        let shared = callback.shared.clone();
        let start = point(1.0, 1.0);
        callback.down(start, None, Instant::now());
        // The release does not fit.
        callback.up(start, Instant::now());
        drop(callback);
        assert_eq!(drain(&shared, &queue), ["overflow", "down"]);
        assert_eq!(shared.overflow.take(), None);
    }

    #[test]
    fn nothing_is_passed_on_after_a_stop() {
        let (callback, queue) = callback(5);
        let shared = callback.shared.clone();
        callback.down(point(1.0, 1.0), None, Instant::now());
        drop(Observer(shared.clone()));
        assert!(drain(&shared, &queue).is_empty());
    }

    #[test]
    fn a_span_covers_everything_included_since_it_was_taken() {
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        let span = Span::new(base);
        assert_eq!(span.take(), None);
        for ms in [20, 10, 30] {
            span.include(at(ms));
        }
        assert_eq!(span.take(), Some((at(10), at(30))));
        assert_eq!(span.take(), None);
        span.include(at(40));
        assert_eq!(span.take(), Some((at(40), at(40))));
    }
}
