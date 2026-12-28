//! Watches the mouse with a passive, listen-only event tap, for as long as a recording
//! lasts.
//!
//! The callback only copies numbers into a bounded queue. A second thread takes them out and
//! looks up what was pressed or scrolled. Dragging and scrolling can report far more often than
//! anyone needs, so the callback passes them on a few dozen times a second.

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

use demonstral_engine::{Button, Extent, IncompleteCause, ScreenPoint};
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

use crate::{Found, Guard};

/// Everything the tap asks for: both mouse buttons, movement while one is held, and scrolling.
/// No other movement, and no keyboard event type.
const OBSERVED: [CGEventType; 7] = [
    CGEventType::LeftMouseDown,
    CGEventType::LeftMouseUp,
    CGEventType::LeftMouseDragged,
    CGEventType::RightMouseDown,
    CGEventType::RightMouseUp,
    CGEventType::RightMouseDragged,
    CGEventType::ScrollWheel,
];

/// Input that may wait for a lookup. Beyond this, more is dropped.
const QUEUE: usize = 256;
/// How often each thread looks up from waiting.
const WAKE: Duration = Duration::from_millis(100);
/// How late an event may be delivered for its own time to be believed.
const LATEST: Duration = Duration::from_secs(5);
/// Movement in points that turns a click into a drag.
const DRAG: f64 = 4.0;
/// Least time between two reports of the same drag or scroll.
const THIN: Duration = Duration::from_millis(16);

fn mask() -> CGEventMask {
    OBSERVED.iter().fold(0, |mask, kind| mask | 1 << kind.0)
}

/// Finds out what is at the place of some input. Can take a moment. Call it only if this may be
/// observed.
pub type Look<'a> = &'a mut dyn FnMut() -> Found;

/// Something the user did, or that was missed.
pub enum Input<'a> {
    /// A button was pressed, somewhere on screen.
    Down {
        at: Instant,
        point: ScreenPoint,
        button: Button,
        /// When the click began with which macOS counts this as a double-click.
        follows: Option<Instant>,
        look: Look<'a>,
    },
    /// The pointer moved with the button held, at least 4 points from where it was pressed at
    /// some time.
    Dragged {
        pressed_at: Instant,
        at: Instant,
        to: ScreenPoint,
    },
    /// The button was released.
    Up {
        /// When it was pressed. Tells which press this belongs to, because others may have
        /// been missed in between.
        pressed_at: Instant,
        at: Instant,
        release: Release,
    },
    Scrolled {
        from: Instant,
        until: Instant,
        /// Where the pointer was at the start.
        place: Place,
        by: Extent,
        look: Look<'a>,
    },
    /// Can come before input that is older, which is then not affected.
    Missed(Missed),
}

/// What a press turned out to be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Release {
    /// Another one within this time could make it a double-click.
    Click { repeat: Duration },
    /// It ended at this place.
    Drag { to: ScreenPoint },
}

/// Where the pointer was. Scrolling at two places that are equal is in the same window.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub point: ScreenPoint,
    /// The window that macOS says receives the input, if it says so.
    pub window: Option<u32>,
}

impl PartialEq for Place {
    fn eq(&self, other: &Self) -> bool {
        self.window == other.window && (self.window.is_some() || self.point == other.point)
    }
}

/// Interactions between these times may be missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Missed {
    pub from: Instant,
    pub until: Instant,
    pub cause: IncompleteCause,
}

/// Receives input in order, on a thread of its own.
pub type Handler = Box<dyn FnMut(Input) + Send>;

/// What the callback queues.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Report {
    Down {
        at: Instant,
        button: Button,
        follows: Option<Instant>,
        place: Place,
    },
    Dragged {
        pressed_at: Instant,
        at: Instant,
        to: ScreenPoint,
    },
    Up {
        pressed_at: Instant,
        at: Instant,
        /// Where a drag ended. `None` after a click.
        dragged_to: Option<ScreenPoint>,
    },
    Scrolled(Scrolled),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Scrolled {
    from: Instant,
    until: Instant,
    place: Place,
    by: Extent,
}

/// The button being held down.
#[derive(Clone, Copy)]
struct Held {
    at: Instant,
    point: ScreenPoint,
    /// The one on the mouse, whatever it counts as.
    is_left: bool,
    button: Button,
    /// It has moved too far to be a click.
    is_drag: bool,
    /// Where it was last, if that was not reported yet, and when.
    unsent: Option<(Instant, ScreenPoint)>,
    /// When its last movement was reported.
    sent: Option<Instant>,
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
    /// When input was dropped because there was too much at once.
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
    queue: SyncSender<Report>,
    /// The press under way, if it was queued.
    held: Cell<Option<Held>>,
    /// When the last press was, if it was a click with the main button.
    clicked: Cell<Option<Instant>>,
    /// Scrolling that was not reported yet.
    unsent: Cell<Option<Scrolled>>,
    /// When scrolling was last reported.
    sent: Cell<Option<Instant>>,
}

impl Callback {
    fn new(shared: Arc<Shared>, queue: SyncSender<Report>) -> Self {
        Self {
            shared,
            queue,
            held: Cell::new(None),
            clicked: Cell::new(None),
            unsent: Cell::new(None),
            sent: Cell::new(None),
        }
    }

    /// Returns whether there was room.
    fn send(&self, report: Report) -> bool {
        self.queue.try_send(report).is_ok()
    }

    /// `count` is how many presses macOS counts as one series, with this one.
    fn down(&self, is_left: bool, button: Button, count: i64, place: Place, at: Instant) {
        if self.held.get().is_some_and(|held| held.is_left != is_left) {
            // Only one button is followed at a time.
            self.shared.overflow.include(at, at);
            return;
        }
        self.send_scrolled(true);
        // The release of a press that was dropped must never be queued, because nothing could
        // tell what it belongs to.
        self.held.set(None);
        let clicked = self.clicked.take();
        let follows = clicked.filter(|_| button == Button::Main && count == 2);
        let report = Report::Down {
            at,
            button,
            follows,
            place,
        };
        if self.send(report) {
            self.shared.waiting.queue(at);
            self.held.set(Some(Held {
                at,
                point: place.point,
                is_left,
                button,
                is_drag: false,
                unsent: None,
                sent: None,
            }));
        } else {
            self.shared.overflow.include(at, at);
        }
    }

    fn moved(&self, is_left: bool, to: ScreenPoint, now: Instant) {
        let Some(mut held) = self.held.get().filter(|held| held.is_left == is_left) else {
            return;
        };
        held.is_drag |= (to.x - held.point.x).hypot(to.y - held.point.y) >= DRAG;
        held.unsent = held.is_drag.then_some((now, to));
        self.held.set(Some(held));
        if held.sent.is_none_or(|sent| now >= sent + THIN) {
            self.send_moved();
        }
    }

    /// Reports where the pointer is, if it moved. Without room, that is left for later.
    fn send_moved(&self) {
        if let Some(mut held) = self.held.get()
            && let Some((at, to)) = held.unsent
            && self.send(Report::Dragged {
                pressed_at: held.at,
                at,
                to,
            })
        {
            held.unsent = None;
            held.sent = Some(at);
            self.held.set(Some(held));
        }
    }

    fn up(&self, is_left: bool, point: ScreenPoint, now: Instant) {
        let Some(mut held) = self.held.get().filter(|held| held.is_left == is_left) else {
            return;
        };
        held.is_drag |= (point.x - held.point.x).hypot(point.y - held.point.y) >= DRAG;
        self.held.set(None);
        let release = Report::Up {
            pressed_at: held.at,
            at: now,
            dragged_to: held.is_drag.then_some(point),
        };
        if !self.send(release) {
            // Without its release, the press is lost as well.
            self.shared.overflow.include(held.at, now);
        } else if !held.is_drag && held.button == Button::Main {
            self.clicked.set(Some(held.at));
        }
    }

    /// `is_momentum` is set when the content still moves after the fingers have left the
    /// trackpad.
    fn scrolled(&self, place: Place, by: Extent, is_momentum: bool, now: Instant) {
        // macOS also reports when fingers touch the trackpad or leave it.
        if by.is_none() {
            return;
        }
        if self.held.get().is_some() {
            // Part of neither the drag nor anything else that is recorded.
            if !is_momentum {
                self.shared.overflow.include(now, now);
            }
            return;
        }
        if self
            .unsent
            .get()
            .is_some_and(|unsent| unsent.place != place)
        {
            self.send_scrolled(true);
        }
        let scrolled = self.unsent.get().map_or(
            Scrolled {
                from: now,
                until: now,
                place,
                by,
            },
            |unsent| Scrolled {
                until: now,
                by: unsent.by.and(by),
                ..unsent
            },
        );
        self.unsent.set(Some(scrolled));
        if self.sent.get().is_none_or(|sent| now >= sent + THIN) {
            self.send_scrolled(false);
        }
    }

    /// Reports scrolling. Without room, it is left for later, or given up if `is_last`.
    fn send_scrolled(&self, is_last: bool) {
        let Some(scrolled) = self.unsent.get() else {
            return;
        };
        if self.send(Report::Scrolled(scrolled)) {
            self.shared.waiting.queue(scrolled.from);
            self.sent.set(Some(scrolled.until));
        } else if is_last {
            self.shared.overflow.include(scrolled.from, scrolled.until);
        } else {
            return;
        }
        self.unsent.set(None);
    }

    /// Reports what was held back. Called several times a second, because nothing else may
    /// happen for a while.
    fn catch_up(&self) {
        self.send_moved();
        self.send_scrolled(false);
    }

    /// macOS stopped delivering events some time after `last_working`.
    fn interrupted(&self, last_working: Instant, now: Instant) {
        self.catch_up();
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

/// What macOS reports about scrolling, which is positive towards the top and the left.
fn extent(vertical: i64, horizontal: i64) -> Extent {
    let towards = |distance: i64| distance.max(0).unsigned_abs();
    Extent {
        up: towards(vertical),
        down: towards(vertical.saturating_neg()),
        left: towards(horizontal),
        right: towards(horizontal.saturating_neg()),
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
        // SAFETY: macOS passes a valid event for every other type.
        let source = Some(unsafe { event.as_ref() });
        let now = happened(CGEvent::timestamp(source), uptime(), Instant::now());
        let number = |field| CGEvent::integer_value_field(source, field);
        let location = CGEvent::location(source);
        let point = ScreenPoint {
            x: location.x,
            y: location.y,
        };
        let place = || {
            let field = CGEventField::MouseEventWindowUnderMousePointerThatCanHandleThisEvent;
            let window = u32::try_from(number(field));
            Place {
                point,
                window: window.ok().filter(|id| *id != 0),
            }
        };
        let count = || number(CGEventField::MouseEventClickState);
        match kind {
            CGEventType::LeftMouseDown => {
                // macOS takes this for a click with the right button.
                let is_secondary = CGEvent::flags(source).contains(CGEventFlags::MaskControl);
                let button = if is_secondary {
                    Button::Secondary
                } else {
                    Button::Main
                };
                callback.down(true, button, count(), place(), now);
            }
            CGEventType::RightMouseDown => {
                callback.down(false, Button::Secondary, count(), place(), now);
            }
            CGEventType::LeftMouseDragged => callback.moved(true, point, now),
            CGEventType::RightMouseDragged => callback.moved(false, point, now),
            CGEventType::LeftMouseUp => callback.up(true, point, now),
            CGEventType::RightMouseUp => callback.up(false, point, now),
            CGEventType::ScrollWheel => {
                let by = extent(
                    number(CGEventField::ScrollWheelEventPointDeltaAxis1),
                    number(CGEventField::ScrollWheelEventPointDeltaAxis2),
                );
                let phase = number(CGEventField::ScrollWheelEventMomentumPhase);
                callback.scrolled(place(), by, phase != 0, now);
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
            callback.catch_up();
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
    queue: &Receiver<Report>,
    repeat: Duration,
    mut look: impl FnMut(Place) -> Found,
    mut handler: impl FnMut(Input),
) {
    loop {
        let next = match queue.try_recv() {
            Ok(report) => Ok(report),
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
            Ok(Report::Down {
                at,
                button,
                follows,
                place,
            }) => {
                shared.waiting.take(at);
                handler(Input::Down {
                    at,
                    point: place.point,
                    button,
                    follows,
                    look: &mut || look(place),
                });
            }
            Ok(Report::Dragged { pressed_at, at, to }) => {
                handler(Input::Dragged { pressed_at, at, to });
            }
            Ok(Report::Up {
                pressed_at,
                at,
                dragged_to,
            }) => handler(Input::Up {
                pressed_at,
                at,
                release: dragged_to.map_or(Release::Click { repeat }, |to| Release::Drag { to }),
            }),
            Ok(Report::Scrolled(Scrolled {
                from,
                until,
                place,
                by,
            })) => {
                shared.waiting.take(from);
                handler(Input::Scrolled {
                    from,
                    until,
                    place,
                    by,
                    look: &mut || look(place),
                });
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Observes the mouse until it is dropped. Create it only once the user has started recording.
pub struct Observer(Arc<Shared>);

impl Observer {
    /// Looks up what is done in one window. `handler` decides whether each may be looked at.
    pub fn start(id: u32, pid: i32, mut handler: Handler) -> Self {
        let shared = Arc::new(Shared::new());
        let (sender, queue) = sync_channel(QUEUE);
        let callback_shared = shared.clone();
        thread::spawn(move || tap(&Callback::new(callback_shared, sender)));
        // The user's own setting.
        let repeat = Duration::try_from_secs_f64(NSEvent::doubleClickInterval());
        let repeat = repeat.unwrap_or(Duration::from_millis(500));
        let worker_shared = shared.clone();
        thread::spawn(move || {
            let mut guard = Guard::new(id, pid);
            work(
                &worker_shared,
                &queue,
                repeat,
                |Place { point, window }| {
                    let point = CGPoint {
                        x: point.x,
                        y: point.y,
                    };
                    autoreleasepool(|_| guard.look(point, window))
                },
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
    /// input that is still waiting to be looked at. Never waits.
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
mod tests {
    use super::*;

    #[test]
    fn observes_mouse_buttons_and_scrolling_but_no_keys_or_other_movement() {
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
        assert_eq!(mask().count_ones(), 7);
    }

    fn callback(size: usize) -> (Callback, Receiver<Report>) {
        let (queue, receiver) = sync_channel(size);
        (Callback::new(Arc::new(Shared::new()), queue), receiver)
    }

    const fn point(x: f64, y: f64) -> ScreenPoint {
        ScreenPoint { x, y }
    }

    const REPEAT: Duration = Duration::from_millis(500);

    impl Callback {
        /// Presses the main button.
        fn press(&self, point: ScreenPoint, at: Instant) {
            let place = Place {
                point,
                window: None,
            };
            self.down(true, Button::Main, 1, place, at);
        }

        fn release(&self, point: ScreenPoint, at: Instant) {
            self.up(true, point, at);
        }
    }

    #[test]
    fn a_press_that_moves_four_points_is_not_a_click() {
        let (callback, queue) = callback(10);
        let start = point(-50.0, 10.0);
        for (path, is_drag) in [
            (vec![], false),
            (vec![point(-47.0, 12.0)], false),
            (vec![point(-46.0, 10.0)], true),
            // Back where it began.
            (vec![point(0.0, 10.0), start], true),
        ] {
            let pressed_at = Instant::now();
            callback.press(start, pressed_at);
            let end = path.last().copied().unwrap_or(start);
            for to in path {
                callback.moved(true, to, pressed_at);
            }
            let at = Instant::now();
            callback.release(end, at);
            assert!(matches!(queue.recv(), Ok(Report::Down { .. })));
            let mut release = queue.recv().unwrap();
            if is_drag {
                assert!(matches!(release, Report::Dragged { .. }), "{release:?}");
                release = queue.recv().unwrap();
            }
            let expected = Report::Up {
                pressed_at,
                at,
                dragged_to: is_drag.then_some(end),
            };
            assert_eq!(release, expected);
        }
        // Released without a press that was seen.
        callback.release(start, Instant::now());
        assert!(queue.try_recv().is_err());
    }

    /// Everything that was queued.
    fn reports(queue: &Receiver<Report>) -> Vec<Report> {
        queue.try_iter().collect()
    }

    #[test]
    fn a_drag_is_reported_now_and_then_and_never_loses_its_last_place() {
        let (callback, queue) = callback(100);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        callback.press(point(0.0, 0.0), start);
        for ms in 1..=100 {
            callback.moved(true, point(ms as f64 * 5.0, 0.0), at(ms));
        }
        callback.catch_up();
        callback.catch_up();
        let moved: Vec<_> = reports(&queue)
            .into_iter()
            .filter_map(|report| match report {
                Report::Dragged { at, to, .. } => Some((at, to.x)),
                _ => None,
            })
            .collect();
        assert!((6..=9).contains(&moved.len()), "{moved:?}");
        assert_eq!(moved[0], (at(1), 5.0));
        assert_eq!(moved.last(), Some(&(at(100), 500.0)));
    }

    #[test]
    fn only_the_second_click_of_a_series_makes_a_double_click() {
        let (callback, queue) = callback(100);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let place = Place {
            point: point(1.0, 1.0),
            window: Some(3),
        };
        let press = |count, ms, button, to| {
            callback.down(true, button, count, place, at(ms));
            callback.up(true, to, at(ms + 5));
        };
        let here = place.point;
        press(1, 0, Button::Main, here);
        press(2, 100, Button::Main, here);
        press(3, 200, Button::Main, here);
        // A drag, and a click with Control, cannot be the first half.
        press(1, 1000, Button::Main, point(50.0, 1.0));
        press(2, 1100, Button::Main, here);
        press(1, 2000, Button::Secondary, here);
        press(2, 2100, Button::Main, here);
        let follows: Vec<_> = reports(&queue)
            .into_iter()
            .filter_map(|report| match report {
                Report::Down { follows, .. } => Some(follows),
                _ => None,
            })
            .collect();
        let mut expected = vec![None; 7];
        expected[1] = Some(at(0));
        assert_eq!(follows, expected);
    }

    #[test]
    fn a_second_button_is_marked_and_does_not_end_the_first() {
        let (callback, queue) = callback(100);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let place = Place {
            point: point(1.0, 1.0),
            window: None,
        };
        callback.down(false, Button::Secondary, 1, place, start);
        callback.press(place.point, at(10));
        callback.release(place.point, at(20));
        callback.up(false, place.point, at(30));
        assert_eq!(callback.shared.overflow.take(), Some((at(10), at(10))));
        let reports = reports(&queue);
        assert!(matches!(
            reports[..],
            [
                Report::Down {
                    button: Button::Secondary,
                    ..
                },
                Report::Up {
                    dragged_to: None,
                    ..
                }
            ]
        ));
    }

    #[test]
    fn scrolling_adds_up_however_it_is_reported() {
        assert_eq!(
            extent(-12, 3),
            Extent {
                down: 12,
                left: 3,
                ..Extent::default()
            }
        );
        let (callback, queue) = callback(100);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let place = |x, window| Place {
            point: point(x, 1.0),
            window: Some(window),
        };
        for ms in 0..100 {
            callback.scrolled(place(ms as f64, 1), extent(-2, 0), false, at(ms));
        }
        callback.scrolled(place(0.0, 1), Extent::default(), false, at(100));
        // In another window, which must not be mixed with the first.
        callback.scrolled(place(0.0, 2), extent(7, 0), false, at(101));
        callback.catch_up();
        let scrolled: Vec<_> = reports(&queue)
            .into_iter()
            .map(|report| match report {
                Report::Scrolled(scrolled) => scrolled,
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(scrolled.len() < 12, "{}", scrolled.len());
        let (last, first) = scrolled.split_last().unwrap();
        assert_eq!((last.place.window, last.by.up), (Some(2), 7));
        assert!(first.iter().all(|part| part.place.window == Some(1)));
        assert_eq!(first.iter().map(|part| part.by.down).sum::<u64>(), 200);
        assert!(first.windows(2).all(|two| two[0].until < two[1].from));
        assert_eq!(
            (first[0].from, first.last().unwrap().until),
            (at(0), at(99))
        );
    }

    #[test]
    fn scrolling_without_room_is_kept_or_marked() {
        let (callback, queue) = callback(1);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let place = Place {
            point: point(1.0, 1.0),
            window: Some(1),
        };
        for ms in [0, 50, 100] {
            callback.scrolled(place, extent(-1, 0), false, at(ms));
        }
        assert_eq!(callback.shared.overflow.take(), None);
        assert_eq!(reports(&queue).len(), 1);
        callback.catch_up();
        let [Report::Scrolled(kept)] = reports(&queue)[..] else {
            panic!("not kept");
        };
        assert_eq!((kept.by.down, kept.from, kept.until), (2, at(50), at(100)));

        // A press would otherwise overtake it.
        callback.scrolled(place, extent(-1, 0), false, at(200));
        callback.scrolled(place, extent(-1, 0), false, at(300));
        callback.press(place.point, at(310));
        assert_eq!(callback.shared.overflow.take(), Some((at(300), at(310))));

        // While a button is held.
        reports(&queue);
        callback.press(place.point, at(400));
        callback.scrolled(place, extent(-1, 0), true, at(410));
        assert_eq!(callback.shared.overflow.take(), None);
        callback.scrolled(place, extent(-1, 0), false, at(420));
        assert_eq!(callback.shared.overflow.take(), Some((at(420), at(420))));
    }

    /// Runs the worker until the queue is empty and closed.
    fn drain(shared: &Shared, queue: &Receiver<Report>) -> Vec<&'static str> {
        let mut seen = Vec::new();
        work(
            shared,
            queue,
            REPEAT,
            |_| Found::Elsewhere,
            |input| {
                seen.push(match input {
                    Input::Down { .. } => "down",
                    Input::Up {
                        release: Release::Click { repeat: REPEAT },
                        ..
                    } => "click",
                    Input::Up { .. } => "drag",
                    Input::Dragged { .. } => "dragged",
                    Input::Scrolled { .. } => "scrolled",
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
        callback.press(start, Instant::now());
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
        callback.press(here, at(1));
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
            REPEAT,
            |_| Found::Elsewhere,
            |input| match input {
                Input::Down { at: pressed, .. } if pressed == at(1) => {
                    seen.push(("down", at(1), at(1)));
                    with(&|callback| {
                        // Takes the last place, so that the end of the drag does not fit, and
                        // neither does the next press.
                        callback.press(here, at(3));
                        callback.release(point(90.0, 1.0), at(4));
                        callback.press(here, at(5));
                    });
                }
                Input::Down { at: pressed, .. } => {
                    seen.push(("down", pressed, pressed));
                    // Ends the loop once the queue is empty.
                    drop(callback.take());
                }
                Input::Up {
                    pressed_at,
                    release,
                    ..
                } => {
                    assert!(matches!(release, Release::Click { .. }));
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
        callback.press(point(1.0, 1.0), at(10));
        callback.interrupted(at(50), at(90));
        assert_eq!(callback.shared.outage.take(), Some((at(10), at(90))));
        // Its release, if it comes after all.
        callback.release(point(1.0, 1.0), at(95));
        assert!(matches!(queue.try_recv(), Ok(Report::Down { .. })));
        assert!(queue.try_recv().is_err());
    }

    #[test]
    fn presses_not_dealt_with_are_known_at_any_moment() {
        let (callback, queue) = callback(5);
        let shared = callback.shared.clone();
        let observer = Observer(shared.clone());
        assert_eq!(observer.unfinished(), []);
        let first = Instant::now();
        callback.press(point(1.0, 1.0), first);
        let since_first = || {
            let unfinished = observer.unfinished();
            assert!(
                matches!(unfinished[..], [Missed { from, cause: IncompleteCause::NotInTime, .. }]
                    if from == first),
                "{unfinished:?}"
            );
        };
        since_first();
        callback.press(point(1.0, 1.0), first + Duration::from_millis(1));
        let callback = Cell::new(Some(callback));
        let mut looked = 0;
        work(
            &shared,
            &queue,
            REPEAT,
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
        callback.press(point(1.0, 1.0), Instant::now());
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
