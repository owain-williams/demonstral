//! Watches for clicks, scrolls and drags with a passive, listen-only event tap, for as long as a recording
//! lasts.
//!
//! The callback only copies numbers into a bounded queue. A second thread takes them out and
//! looks up what was used.

use std::{
    cell::Cell,
    ffi::c_void,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

use demonstral_engine::{Button, Extent, IncompleteCause, SCROLL_ENDS, ScreenPoint};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSEvent;
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, CGPoint, kCFRunLoopCommonModes,
    kCFRunLoopDefaultMode,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventMask, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};

use crate::{Found, Guard, Selection};

/// Everything the tap asks for: the main and right mouse buttons, movement while one of them is
/// held, and scrolling. No other movement, and no keyboard event type.
const OBSERVED: [CGEventType; 7] = [
    CGEventType::LeftMouseDown,
    CGEventType::LeftMouseUp,
    CGEventType::LeftMouseDragged,
    CGEventType::RightMouseDown,
    CGEventType::RightMouseUp,
    CGEventType::RightMouseDragged,
    CGEventType::ScrollWheel,
];

/// Input that may wait for a lookup. Beyond this, more are dropped.
const QUEUE: usize = 256;
/// How often each thread looks up from waiting.
const WAKE: Duration = Duration::from_millis(100);
/// How late an event may be delivered for its own time to be believed.
const LATEST: Duration = Duration::from_secs(5);
/// Movement in points that turns a click into a drag.
const DRAG: f64 = 4.0;
/// Least time between two reports of a drag or scroll that goes on.
const REPORT: Duration = Duration::from_millis(25);

fn mask() -> CGEventMask {
    OBSERVED.iter().fold(0, |mask, kind| mask | 1 << kind.0)
}

/// Something the user did, or that was missed.
pub enum Input<'a> {
    /// A button was pressed, somewhere on screen.
    Down {
        at: Instant,
        point: ScreenPoint,
        button: Button,
        /// macOS counts it as the second press of a double-click in the same window.
        is_second: bool,
        /// Finds out what was pressed. Can take a moment. Call it only if this may be
        /// observed.
        look: &'a mut dyn FnMut() -> Found,
    },
    /// The pointer has moved far enough for a drag since the button was pressed, and is here now.
    Dragged {
        pressed_at: Instant,
        at: Instant,
        point: ScreenPoint,
    },
    /// The button was released. After a drag, this comes after a `Dragged` to the same place.
    Up {
        /// When it was pressed. Tells which press this belongs to, because others may have
        /// been missed in between.
        pressed_at: Instant,
        at: Instant,
        /// Another click until then may make it a double-click.
        open_until: Instant,
    },
    /// Something was scrolled.
    Scrolled {
        from: Instant,
        until: Instant,
        extent: Extent,
        /// This does not go on from the scroll before it.
        is_new: bool,
        /// The same as for a press.
        look: &'a mut dyn FnMut() -> Found,
    },
    /// Can come before input that is older, which is then not affected.
    Missed(Missed),
}

/// Input between these times may be missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Missed {
    pub from: Instant,
    pub until: Instant,
    pub cause: IncompleteCause,
}

/// Receives input in order, on a thread of its own.
pub type Handler = Box<dyn FnMut(Input) + Send>;

/// Where something was done, and the window that macOS says receives it, if it says so.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    point: CGPoint,
    window: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Queued {
    Down {
        at: Instant,
        spot: Spot,
        button: Button,
        is_second: bool,
    },
    Dragged {
        pressed_at: Instant,
        at: Instant,
        point: CGPoint,
    },
    Up {
        pressed_at: Instant,
        at: Instant,
        /// Where a drag ended. `None` for a click.
        dragged_to: Option<CGPoint>,
    },
    Scrolled(Scrolling),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Scrolling {
    from: Instant,
    until: Instant,
    spot: Spot,
    extent: Extent,
    is_new: bool,
}

/// The physical button, whatever it counts as.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
}

/// The button being held down.
#[derive(Clone, Copy)]
struct Held {
    side: Side,
    at: Instant,
    point: CGPoint,
    /// When it was last reported to have moved, if it has moved too far to be a click.
    dragged_at: Option<Instant>,
}

/// The scroll that may still go on.
#[derive(Clone, Copy)]
struct LastScroll {
    until: Instant,
    window: Option<u32>,
    reported_at: Instant,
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

    fn include(&self, from: Instant, until: Instant) {
        self.until
            .fetch_max(nanos(self.base, until), Ordering::SeqCst);
        self.from
            .fetch_min(nanos(self.base, from), Ordering::SeqCst);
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

fn nanos(base: Instant, at: Instant) -> u64 {
    at.saturating_duration_since(base).as_nanos() as u64
}

/// Which presses and scrolls have been queued but not dealt with, readable without waiting for anyone.
struct Waiting {
    base: Instant,
    /// Nanoseconds from `base` to the press being looked at. `u64::MAX` if there is none.
    current: AtomicU64,
    /// The same for the press that was queued last.
    latest: AtomicU64,
    queued: AtomicU64,
    taken: AtomicU64,
}

impl Waiting {
    fn new(base: Instant) -> Self {
        Self {
            base,
            current: AtomicU64::new(u64::MAX),
            latest: AtomicU64::new(0),
            queued: AtomicU64::new(0),
            taken: AtomicU64::new(0),
        }
    }

    fn queue(&self, at: Instant) {
        self.latest.store(nanos(self.base, at), Ordering::SeqCst);
        self.queued.fetch_add(1, Ordering::SeqCst);
    }

    fn take(&self, at: Instant) {
        self.current.store(nanos(self.base, at), Ordering::SeqCst);
        self.taken.fetch_add(1, Ordering::SeqCst);
    }

    /// The queue was found empty.
    fn clear(&self) {
        self.current.store(u64::MAX, Ordering::SeqCst);
    }

    /// The time of the oldest press that is not dealt with.
    fn oldest(&self) -> Option<Instant> {
        let mut since = self.current.load(Ordering::SeqCst);
        if since == u64::MAX {
            // `current` is kept until the queue is empty, so this one has only just come in.
            if self.queued.load(Ordering::SeqCst) <= self.taken.load(Ordering::SeqCst) {
                return None;
            }
            since = self.latest.load(Ordering::SeqCst);
        }
        Some(self.base + Duration::from_nanos(since))
    }
}

/// What the two threads and the owner share.
struct Shared {
    is_stopped: AtomicBool,
    /// Whether macOS delivers events, as far as is known.
    is_working: AtomicBool,
    /// When input was dropped because the queue was full.
    overflow: Span,
    /// When macOS delivered nothing.
    outage: Span,
    waiting: Waiting,
}

impl Shared {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            is_stopped: AtomicBool::new(false),
            is_working: AtomicBool::new(true),
            overflow: Span::new(now),
            outage: Span::new(now),
            waiting: Waiting::new(now),
        }
    }

    /// What was missed since this was last asked.
    fn take_missed(&self) -> impl Iterator<Item = Missed> {
        [
            (&self.overflow, IncompleteCause::QueueFull),
            (&self.outage, IncompleteCause::ObserverStopped),
        ]
        .into_iter()
        .filter_map(|(span, cause)| {
            let (from, until) = span.take()?;
            Some(Missed { from, until, cause })
        })
    }

    fn is_stopped(&self) -> bool {
        self.is_stopped.load(Ordering::SeqCst)
    }
}

/// What the callback uses. It stays on the thread of the tap.
struct Callback {
    shared: Arc<Shared>,
    queue: SyncSender<Queued>,
    /// The press under way, if it was queued.
    held: Cell<Option<Held>>,
    /// The window of the last press, if that was the first of the main button there.
    clicked: Cell<Option<Option<u32>>>,
    scroll: Cell<Option<LastScroll>>,
    /// Scrolled, but not queued yet.
    unsent: Cell<Option<Scrolling>>,
}

impl Callback {
    fn new(shared: Arc<Shared>, queue: SyncSender<Queued>) -> Self {
        Self {
            shared,
            queue,
            held: Cell::new(None),
            clicked: Cell::new(None),
            scroll: Cell::new(None),
            unsent: Cell::new(None),
        }
    }

    /// Returns whether there was room.
    fn send(&self, input: Queued) -> bool {
        self.queue.try_send(input).is_ok()
    }

    /// `clicks` is how many clicks in a row macOS counts with this one.
    fn down(&self, side: Side, button: Button, clicks: i64, spot: Spot, at: Instant) {
        if self.held.get().is_some_and(|held| held.side != side) {
            // Only one button is followed at a time.
            self.shared.overflow.include(at, at);
            return;
        }
        self.end_scroll();
        // The release of a press that was dropped must never be queued, because nothing could
        // tell what it belongs to.
        self.held.set(None);
        let is_main = button == Button::Main;
        let is_second = is_main && clicks == 2 && self.clicked.get() == Some(spot.window);
        self.clicked
            .set((is_main && !is_second).then_some(spot.window));
        let press = Queued::Down {
            at,
            spot,
            button,
            is_second,
        };
        if self.send(press) {
            self.shared.waiting.queue(at);
            self.held.set(Some(Held {
                side,
                at,
                point: spot.point,
                dragged_at: None,
            }));
        } else {
            self.shared.overflow.include(at, at);
        }
    }

    fn dragged(&self, side: Side, to: CGPoint, now: Instant) {
        let Some(mut held) = self.held.get().filter(|held| held.side == side) else {
            return;
        };
        let is_far = (to.x - held.point.x).hypot(to.y - held.point.y) >= DRAG;
        let is_due = match held.dragged_at {
            Some(last) => now.saturating_duration_since(last) >= REPORT,
            None => is_far,
        };
        if !is_due {
            return;
        }
        held.dragged_at = Some(now);
        self.held.set(Some(held));
        let drag = Queued::Dragged {
            pressed_at: held.at,
            at: now,
            point: to,
        };
        if !self.send(drag) {
            self.shared.overflow.include(now, now);
        }
    }

    fn up(&self, side: Side, point: CGPoint, now: Instant) {
        self.dragged(side, point, now);
        let Some(held) = self.held.get().filter(|held| held.side == side) else {
            return;
        };
        self.held.set(None);
        let release = Queued::Up {
            pressed_at: held.at,
            at: now,
            dragged_to: held.dragged_at.map(|_| point),
        };
        if !self.send(release) {
            // Without its release, the press is lost as well.
            self.shared.overflow.include(held.at, now);
        }
    }

    fn scrolled(&self, spot: Spot, extent: Extent, now: Instant) {
        if extent == Extent::default() {
            // Such as when fingers come to rest on a trackpad.
            return;
        }
        if self.held.get().is_some() {
            // Only one thing is followed at a time.
            self.shared.overflow.include(now, now);
            return;
        }
        let last = self.scroll.get().filter(|last| {
            last.window == spot.window && now.saturating_duration_since(last.until) < SCROLL_ENDS
        });
        if last.is_none() {
            self.end_scroll();
        }
        let mut unsent = self.unsent.get().unwrap_or(Scrolling {
            from: now,
            until: now,
            spot,
            extent: Extent::default(),
            is_new: last.is_none(),
        });
        unsent.until = now;
        unsent.extent.add(extent);
        self.unsent.set(Some(unsent));
        self.scroll.set(Some(LastScroll {
            until: now,
            window: spot.window,
            reported_at: last.map_or(now, |last| last.reported_at),
        }));
        if last.is_none_or(|last| now.saturating_duration_since(last.reported_at) >= REPORT) {
            self.report_scroll(now);
        }
    }

    /// Queues what was scrolled since the last time. If there is no room, it stays for the next
    /// time. Returns whether nothing is left.
    fn report_scroll(&self, now: Instant) -> bool {
        let Some(unsent) = self.unsent.get() else {
            return true;
        };
        if !self.send(Queued::Scrolled(unsent)) {
            return false;
        }
        self.shared.waiting.queue(unsent.from);
        self.unsent.set(None);
        if let Some(mut last) = self.scroll.get() {
            last.reported_at = now;
            self.scroll.set(Some(last));
        }
        true
    }

    /// Whatever is scrolled next is another scroll.
    fn end_scroll(&self) {
        let until = self.scroll.take().map(|last| last.until);
        if let Some(until) = until
            && !self.report_scroll(until)
            && let Some(lost) = self.unsent.take()
        {
            self.shared.overflow.include(lost.from, lost.until);
        }
    }

    /// macOS stopped delivering events some time after `last_working`.
    fn interrupted(&self, last_working: Instant, now: Instant) {
        self.end_scroll();
        self.clicked.set(None);
        // The release of a press under way may be missing.
        let held = self.held.take().map(|held| held.at);
        let from = held.map_or(last_working, |at| at.min(last_working));
        self.shared.outage.include(from, now);
    }
}

/// `CLOCK_UPTIME_RAW` in macOS's `time.h`, the clock behind `Instant`.
const UPTIME: u32 = 8;

unsafe extern "C" {
    safe fn clock_gettime_nsec_np(clock: u32) -> u64;
}

/// Nanoseconds since startup, without time asleep.
fn uptime() -> u64 {
    clock_gettime_nsec_np(UPTIME)
}

/// When an event happened, which is a little before it is delivered. A screenshot taken in
/// between must not count as from before it. `timestamp` is documented only as "roughly,
/// nanoseconds since startup", so one that makes no sense is ignored.
fn happened(timestamp: u64, uptime: u64, now: Instant) -> Instant {
    let age = uptime.checked_sub(timestamp).map(Duration::from_nanos);
    age.filter(|age| *age <= LATEST)
        .and_then(|age| now.checked_sub(age))
        .unwrap_or(now)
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
        // SAFETY: macOS passes a valid event for every other type.
        let source = Some(unsafe { event.as_ref() });
        let now = happened(CGEvent::timestamp(source), uptime(), Instant::now());
        let point = CGEvent::location(source);
        let field = |field| CGEvent::integer_value_field(source, field);
        let spot = || {
            let id = CGEventField::MouseEventWindowUnderMousePointerThatCanHandleThisEvent;
            let window = u32::try_from(field(id)).ok().filter(|id| *id != 0);
            Spot { point, window }
        };
        let clicks = || field(CGEventField::MouseEventClickState);
        match kind {
            CGEventType::LeftMouseDown => {
                // macOS takes this for a click with the right button.
                let is_right = CGEvent::flags(source).contains(CGEventFlags::MaskControl);
                let button = if is_right {
                    Button::Right
                } else {
                    Button::Main
                };
                callback.down(Side::Left, button, clicks(), spot(), now);
            }
            CGEventType::RightMouseDown => {
                callback.down(Side::Right, Button::Right, clicks(), spot(), now);
            }
            CGEventType::LeftMouseDragged => callback.dragged(Side::Left, point, now),
            CGEventType::RightMouseDragged => callback.dragged(Side::Right, point, now),
            CGEventType::LeftMouseUp => callback.up(Side::Left, point, now),
            CGEventType::RightMouseUp => callback.up(Side::Right, point, now),
            CGEventType::ScrollWheel => {
                // Positive towards the top and left of the content, also with natural scrolling.
                let delta = |axis| field(axis) as f64;
                let extent = Extent::new(
                    -delta(CGEventField::ScrollWheelEventPointDeltaAxis2),
                    -delta(CGEventField::ScrollWheelEventPointDeltaAxis1),
                );
                callback.scrolled(spot(), extent, now);
            }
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
            shared.outage.include(last_working, now);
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
            // The last part of a scroll, which no other event follows.
            callback.report_scroll(Instant::now());
            if !tap.is_enabled() {
                shared.is_working.store(false, Ordering::SeqCst);
                callback.interrupted(last_working, Instant::now());
                break;
            }
            last_working = Instant::now();
        }
    }
}

/// Passes on what the callback queued, until the tap has stopped.
fn work(
    shared: &Shared,
    queue: &Receiver<Queued>,
    double_click: Duration,
    mut look: impl FnMut(Spot) -> Found,
    mut handler: impl FnMut(Input),
) {
    loop {
        let next = match queue.try_recv() {
            Ok(input) => Ok(input),
            Err(TryRecvError::Disconnected) => Err(RecvTimeoutError::Disconnected),
            Err(TryRecvError::Empty) => {
                shared.waiting.clear();
                queue.recv_timeout(WAKE)
            }
        };
        for missed in shared.take_missed() {
            handler(Input::Missed(missed));
        }
        if shared.is_stopped() {
            return;
        }
        match next {
            Ok(Queued::Down {
                at,
                spot,
                button,
                is_second,
            }) => {
                shared.waiting.take(at);
                handler(Input::Down {
                    at,
                    point: on_screen(spot.point),
                    button,
                    is_second,
                    look: &mut || look(spot),
                });
            }
            Ok(Queued::Dragged {
                pressed_at,
                at,
                point,
            }) => handler(Input::Dragged {
                pressed_at,
                at,
                point: on_screen(point),
            }),
            Ok(Queued::Up {
                pressed_at,
                at,
                dragged_to,
            }) => {
                if let Some(point) = dragged_to {
                    handler(Input::Dragged {
                        pressed_at,
                        at,
                        point: on_screen(point),
                    });
                }
                handler(Input::Up {
                    pressed_at,
                    at,
                    open_until: at + double_click,
                });
            }
            Ok(Queued::Scrolled(scrolled)) => {
                shared.waiting.take(scrolled.from);
                handler(Input::Scrolled {
                    from: scrolled.from,
                    until: scrolled.until,
                    extent: scrolled.extent,
                    is_new: scrolled.is_new,
                    look: &mut || look(scrolled.spot),
                });
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn on_screen(point: CGPoint) -> ScreenPoint {
    ScreenPoint {
        x: point.x,
        y: point.y,
    }
}

/// How long after a click another one makes it a double-click, as set by the user.
fn double_click_interval() -> Duration {
    // The longest that System Settings offers is much shorter than this limit.
    let seconds = NSEvent::doubleClickInterval().clamp(0.0, 10.0);
    Duration::try_from_secs_f64(seconds).unwrap_or(Duration::from_millis(500))
}

/// Observes clicks, scrolls and drags until it is dropped. Create it only once the user has started recording.
pub struct Observer(Arc<Shared>);

impl Observer {
    /// Looks up what is used in the selected windows. `handler` decides whether each may be
    /// looked at.
    pub fn start(selection: Selection, mut handler: Handler) -> Self {
        let shared = Arc::new(Shared::new());
        let (sender, queue) = sync_channel(QUEUE);
        let callback_shared = shared.clone();
        thread::spawn(move || {
            tap(&Callback::new(callback_shared, sender));
        });
        let worker_shared = shared.clone();
        let double_click = double_click_interval();
        thread::spawn(move || {
            let mut guard = Guard::new(selection);
            work(
                &worker_shared,
                &queue,
                double_click,
                |spot| autoreleasepool(|_| guard.look(spot.point, spot.window)),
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

    /// Tells when the oldest press or scroll was that has not been passed on, or is being passed on now.
    /// Never waits, and also works after the observer is dropped.
    pub fn waiting(&self) -> impl Fn() -> Option<Instant> + Send + 'static {
        let shared = self.0.clone();
        move || shared.waiting.oldest()
    }

    /// What would be lost if observing ended now: what was missed but not passed on yet, and
    /// presses and scrolls that are still waiting to be looked at. Never waits.
    pub fn unfinished(&self) -> Vec<Missed> {
        let waiting = self.0.waiting.oldest().map(|from| Missed {
            from,
            until: Instant::now().max(from),
            cause: IncompleteCause::NotInTime,
        });
        self.0.take_missed().chain(waiting).collect()
    }
}

impl Drop for Observer {
    /// Nothing is passed on from here on. The tap itself is gone a moment later.
    fn drop(&mut self) {
        self.0.is_stopped.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod baseline_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const DOUBLE_CLICK: Duration = Duration::from_millis(400);

    #[test]
    fn observes_two_mouse_buttons_and_scrolling_and_nothing_else() {
        let bit = |kind: CGEventType| 1_u64 << kind.0;
        for kind in [
            CGEventType::KeyDown,
            CGEventType::KeyUp,
            CGEventType::FlagsChanged,
            CGEventType::MouseMoved,
            CGEventType::OtherMouseDown,
        ] {
            assert_eq!(mask() & bit(kind), 0, "{kind:?}");
        }
        let expected = [
            CGEventType::LeftMouseDown,
            CGEventType::LeftMouseUp,
            CGEventType::LeftMouseDragged,
            CGEventType::RightMouseDown,
            CGEventType::RightMouseUp,
            CGEventType::RightMouseDragged,
            CGEventType::ScrollWheel,
        ];
        let expected = expected.into_iter().map(bit).fold(0, |all, bit| all | bit);
        assert_eq!(mask(), expected);
    }

    fn callback(size: usize) -> (Callback, Receiver<Queued>) {
        let (queue, receiver) = sync_channel(size);
        (Callback::new(Arc::new(Shared::new()), queue), receiver)
    }

    impl Callback {
        /// The first press of the main button.
        fn press(&self, point: CGPoint, window: Option<u32>, at: Instant) {
            let spot = Spot { point, window };
            self.down(Side::Left, Button::Main, 1, spot, at);
        }

        fn release(&self, point: CGPoint, at: Instant) {
            self.up(Side::Left, point, at);
        }
    }

    const fn point(x: f64, y: f64) -> CGPoint {
        CGPoint { x, y }
    }

    /// Everything in the queue.
    fn queued(queue: &Receiver<Queued>) -> Vec<Queued> {
        queue.try_iter().collect()
    }

    #[test]
    fn a_press_that_moves_four_points_is_a_drag() {
        let (callback, queue) = callback(10);
        let start = point(-50.0, 10.0);
        for (path, expected) in [
            (vec![], None),
            (vec![point(-47.0, 12.0)], None),
            (vec![point(-46.0, 10.0)], Some(point(-46.0, 10.0))),
            // Back where it began.
            (vec![point(0.0, 10.0), start], Some(start)),
        ] {
            let pressed_at = Instant::now();
            callback.press(start, Some(3), pressed_at);
            let end = path.last().copied().unwrap_or(start);
            let first = path.first().copied();
            for to in path {
                callback.dragged(Side::Left, to, pressed_at);
            }
            let at = Instant::now();
            callback.release(end, at);
            let queued = queued(&queue);
            assert!(matches!(queued[0], Queued::Down { .. }));
            let release = Queued::Up {
                pressed_at,
                at,
                dragged_to: expected,
            };
            assert_eq!(queued.last(), Some(&release), "{end:?}");
            let drag = first.filter(|_| expected.is_some());
            let drag = drag.map(|point| Queued::Dragged {
                pressed_at,
                at: pressed_at,
                point,
            });
            assert_eq!(queued.get(1).filter(|_| queued.len() > 2), drag.as_ref());
        }
        // Released, or moved, without a press that was seen.
        callback.dragged(Side::Left, point(9.0, 9.0), Instant::now());
        callback.release(start, Instant::now());
        assert!(queue.try_recv().is_err());
    }

    #[test]
    fn a_long_drag_is_reported_at_intervals_and_with_its_end() {
        let (callback, queue) = callback(100);
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        callback.press(point(0.0, 0.0), None, at(0));
        for ms in 1..=1000 {
            callback.dragged(Side::Left, point(ms as f64, 0.0), at(ms));
        }
        callback.release(point(1000.0, 3.0), at(1001));
        let queued = queued(&queue);
        assert!((30..=43).contains(&queued.len()), "{}", queued.len());
        assert_eq!(
            queued.last(),
            Some(&Queued::Up {
                pressed_at: at(0),
                at: at(1001),
                dragged_to: Some(point(1000.0, 3.0)),
            })
        );
    }

    #[test]
    fn only_a_second_press_in_the_same_window_can_make_a_double_click() {
        let is_second = |presses: &[(Button, i64, u32)]| {
            let (callback, queue) = callback(100);
            for &(button, clicks, window) in presses {
                let spot = Spot {
                    point: point(1.0, 1.0),
                    window: Some(window),
                };
                callback.down(Side::Left, button, clicks, spot, Instant::now());
                callback.release(spot.point, Instant::now());
            }
            let second: Vec<_> = queue
                .try_iter()
                .filter_map(|input| match input {
                    Queued::Down { is_second, .. } => Some(is_second),
                    _ => None,
                })
                .collect();
            second
        };
        let (main, right) = (Button::Main, Button::Right);
        assert_eq!(is_second(&[(main, 1, 3), (main, 2, 3)]), [false, true]);
        // Such as an item of a menu that the first click opened.
        assert_eq!(is_second(&[(main, 1, 3), (main, 2, 4)]), [false, false]);
        assert_eq!(is_second(&[(main, 1, 3), (main, 1, 3)]), [false, false]);
        assert_eq!(is_second(&[(right, 1, 3), (right, 2, 3)]), [false, false]);
        assert_eq!(is_second(&[(right, 1, 3), (main, 2, 3)]), [false, false]);
        let three = [(main, 1, 3), (main, 2, 3), (main, 3, 3)];
        assert_eq!(is_second(&three), [false, true, false]);
    }

    #[test]
    fn what_is_done_while_a_button_is_held_is_marked_as_missed() {
        let (callback, queue) = callback(10);
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        let spot = Spot {
            point: point(1.0, 1.0),
            window: None,
        };
        callback.press(spot.point, None, at(1));
        callback.down(Side::Right, Button::Right, 1, spot, at(2));
        callback.up(Side::Right, spot.point, at(3));
        callback.scrolled(spot, Extent::new(0.0, 5.0), at(4));
        assert_eq!(callback.shared.overflow.take(), Some((at(2), at(4))));
        callback.release(spot.point, at(5));
        let queued = queued(&queue);
        assert_eq!(queued.len(), 2);
        assert!(matches!(queued[1], Queued::Up { pressed_at, .. } if pressed_at == at(1)));
    }

    /// When each reported part of a scroll began and ended, how far it went, and whether it is
    /// another scroll.
    fn scrolls(queue: &Receiver<Queued>, base: Instant) -> Vec<(u128, u128, f64, bool)> {
        let ms = |at: Instant| (at - base).as_millis();
        let scrolls = queue.try_iter().filter_map(|input| match input {
            Queued::Scrolled(part) => {
                Some((ms(part.from), ms(part.until), part.extent.down, part.is_new))
            }
            _ => None,
        });
        scrolls.collect()
    }

    #[test]
    fn a_scroll_is_reported_in_parts_and_nothing_of_it_is_lost() {
        let (callback, queue) = callback(3);
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        let spot = |window| Spot {
            point: point(1.0, 1.0),
            window: Some(window),
        };
        let down = Extent::new(0.0, 5.0);
        callback.scrolled(spot(3), Extent::default(), at(0));
        for ms in [10, 20, 30, 40, 45] {
            callback.scrolled(spot(3), down, at(ms));
        }
        assert!(callback.report_scroll(at(100)));
        callback.scrolled(spot(3), down, at(544));
        // There is no room for these at first.
        callback.scrolled(spot(3), down, at(600));
        callback.scrolled(spot(3), down, at(640));
        assert!(!callback.report_scroll(at(700)));
        let expected = [
            (10, 10, 5.0, true),
            (20, 40, 15.0, false),
            (45, 45, 5.0, false),
        ];
        assert_eq!(scrolls(&queue, base), expected);
        assert!(callback.report_scroll(at(800)));
        assert_eq!(scrolls(&queue, base), [(544, 640, 15.0, false)]);
        assert_eq!(callback.shared.overflow.take(), None);

        // Another one after half a second, in another window, and after a press.
        callback.scrolled(spot(3), down, at(1140));
        callback.scrolled(spot(4), down, at(1150));
        assert_eq!(
            scrolls(&queue, base),
            [(1140, 1140, 5.0, true), (1150, 1150, 5.0, true)]
        );
        callback.scrolled(spot(4), down, at(1160));
        callback.press(point(1.0, 1.0), Some(4), at(1170));
        callback.release(point(1.0, 1.0), at(1180));
        assert_eq!(scrolls(&queue, base), [(1160, 1160, 5.0, false)]);
        callback.scrolled(spot(4), down, at(1190));
        assert_eq!(scrolls(&queue, base), [(1190, 1190, 5.0, true)]);
    }

    /// Runs the worker until the queue is empty and closed.
    fn drain(shared: &Shared, queue: &Receiver<Queued>) -> Vec<&'static str> {
        let mut seen = Vec::new();
        work(
            shared,
            queue,
            DOUBLE_CLICK,
            |_| Found::Elsewhere,
            |input| {
                seen.push(match input {
                    Input::Down { .. } => "down",
                    Input::Dragged { .. } => "drag",
                    Input::Up { .. } => "release",
                    Input::Scrolled { .. } => "scroll",
                    Input::Missed(missed) => {
                        assert!(missed.from <= missed.until);
                        match missed.cause {
                            IncompleteCause::QueueFull => "overflow",
                            _ => "outage",
                        }
                    }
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
        callback.press(start, None, Instant::now());
        // The release does not fit.
        callback.release(start, Instant::now());
        drop(callback);
        assert_eq!(drain(&shared, &queue), ["overflow", "down"]);
        assert_eq!(shared.overflow.take(), None);
    }

    /// The queue fills up behind a press that is being looked at, then has room again.
    #[test]
    fn a_release_is_never_paired_with_another_press_after_an_overflow() {
        let (callback, queue) = callback(2);
        let shared = callback.shared.clone();
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        let here = point(1.0, 1.0);
        callback.press(here, None, at(1));
        callback.release(here, at(2));
        let callback = Cell::new(Some(callback));
        let with = |act: &dyn Fn(&Callback)| {
            let taken = callback.take().unwrap();
            act(&taken);
            callback.set(Some(taken));
        };
        let mut seen = Vec::new();
        work(
            &shared,
            &queue,
            DOUBLE_CLICK,
            |_| Found::Elsewhere,
            |input| match input {
                Input::Down { at: pressed, .. } if pressed == at(1) => {
                    seen.push(("down", at(1), at(1)));
                    with(&|callback| {
                        // Takes the last place, so that the end of the drag does not fit, and
                        // neither does the next press.
                        callback.press(here, None, at(3));
                        callback.release(point(90.0, 1.0), at(4));
                        callback.press(here, None, at(5));
                    });
                }
                Input::Down { at: pressed, .. } => {
                    seen.push(("down", pressed, pressed));
                    // Ends the loop once the queue is empty.
                    drop(callback.take());
                }
                Input::Up {
                    pressed_at,
                    at: released_at,
                    open_until,
                } => {
                    assert_eq!(open_until, released_at + DOUBLE_CLICK);
                    seen.push(("click", pressed_at, pressed_at));
                    // There is room for this one, but not for the press it belongs to.
                    with(&|callback| callback.release(here, at(6)));
                }
                Input::Missed(missed) => seen.push(("missed", missed.from, missed.until)),
                Input::Dragged { .. } | Input::Scrolled { .. } => panic!("neither was done"),
            },
        );
        assert_eq!(
            seen,
            [
                ("down", at(1), at(1)),
                // Includes the press that lost its release.
                ("missed", at(3), at(5)),
                ("click", at(1), at(1)),
                ("down", at(3), at(3)),
            ]
        );
    }

    #[test]
    fn a_press_cut_off_by_an_outage_counts_as_missed() {
        let (callback, queue) = callback(5);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        callback.press(point(1.0, 1.0), None, at(10));
        callback.interrupted(at(50), at(90));
        assert_eq!(callback.shared.outage.take(), Some((at(10), at(90))));
        // Its release, if it comes after all.
        callback.release(point(1.0, 1.0), at(95));
        assert!(matches!(queue.try_recv(), Ok(Queued::Down { .. })));
        assert!(queue.try_recv().is_err());
    }

    #[test]
    fn presses_not_dealt_with_are_known_at_any_moment() {
        let (callback, queue) = callback(5);
        let shared = callback.shared.clone();
        let observer = Observer(shared.clone());
        assert_eq!(observer.unfinished(), []);
        let first = Instant::now();
        callback.press(point(1.0, 1.0), None, first);
        let since_first = || {
            let unfinished = observer.unfinished();
            assert!(
                matches!(unfinished[..], [Missed { from, cause: IncompleteCause::NotInTime, .. }]
                    if from == first),
                "{unfinished:?}"
            );
        };
        since_first();
        callback.press(point(1.0, 1.0), None, first + Duration::from_millis(1));
        let callback = Cell::new(Some(callback));
        let mut looked = 0;
        work(
            &shared,
            &queue,
            DOUBLE_CLICK,
            |_| Found::Elsewhere,
            |input| {
                if let Input::Down { at, .. } = input {
                    looked += 1;
                    if at == first {
                        since_first();
                    } else {
                        let unfinished = observer.unfinished();
                        assert_eq!(unfinished[0].from, at);
                    }
                }
                if looked == 2 {
                    drop(callback.take());
                }
            },
        );
        shared.waiting.clear();
        assert_eq!(observer.unfinished(), []);
        shared.overflow.include(first, first);
        assert_eq!(observer.unfinished()[0].cause, IncompleteCause::QueueFull);
    }

    #[test]
    fn an_event_counts_from_when_it_happened_if_its_time_makes_sense() {
        let now = Instant::now();
        let ms = |ms: u64| ms * 1_000_000;
        assert_eq!(
            happened(ms(9_970), ms(10_000), now),
            now - Duration::from_millis(30)
        );
        // In the future, far too old, and none at all.
        for timestamp in [ms(10_001), ms(4_000), 0] {
            assert_eq!(happened(timestamp, ms(10_000), now), now);
        }
        assert!(uptime() > 0);
    }

    #[test]
    fn nothing_is_passed_on_after_a_stop() {
        let (callback, queue) = callback(5);
        let shared = callback.shared.clone();
        callback.press(point(1.0, 1.0), None, Instant::now());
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
            span.include(at(ms), at(ms));
        }
        assert_eq!(span.take(), Some((at(10), at(30))));
        assert_eq!(span.take(), None);
        span.include(at(40), at(40));
        assert_eq!(span.take(), Some((at(40), at(40))));
    }
}
