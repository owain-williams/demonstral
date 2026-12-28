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
        mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel},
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

use crate::{Found, Guard, Selection};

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
/// How late an event may be delivered for its own time to be believed.
const LATEST: Duration = Duration::from_secs(5);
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
    Up {
        /// When it was pressed. Tells which press this belongs to, because others may have
        /// been missed in between.
        pressed_at: Instant,
        at: Instant,
        is_click: bool,
    },
    /// Can come before input that is older, which is then not affected.
    Missed(Missed),
}

/// Clicks between these times may be missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Missed {
    pub from: Instant,
    pub until: Instant,
    pub cause: IncompleteCause,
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
        pressed_at: Instant,
        at: Instant,
        is_click: bool,
    },
}

/// The button being held down.
#[derive(Clone, Copy)]
struct Held {
    at: Instant,
    point: CGPoint,
    /// It has moved too far to be a click.
    is_drag: bool,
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

/// Which presses have been queued but not dealt with, readable without waiting for anyone.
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
    /// When presses were dropped because the queue was full.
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
    queue: SyncSender<Press>,
    /// The press under way, if it was queued.
    held: Cell<Option<Held>>,
}

impl Callback {
    /// Returns whether there was room.
    fn send(&self, press: Press) -> bool {
        self.queue.try_send(press).is_ok()
    }

    fn down(&self, point: CGPoint, window: Option<u32>, at: Instant) {
        // The release of a press that was dropped must never be queued, because nothing could
        // tell what it belongs to.
        self.held.set(None);
        if self.send(Press::Down { at, point, window }) {
            self.shared.waiting.queue(at);
            self.held.set(Some(Held {
                at,
                point,
                is_drag: false,
            }));
        } else {
            self.shared.overflow.include(at, at);
        }
    }

    fn moved(&self, to: CGPoint) {
        if let Some(mut held) = self.held.get() {
            held.is_drag |= (to.x - held.point.x).hypot(to.y - held.point.y) >= DRAG;
            self.held.set(Some(held));
        }
    }

    fn up(&self, point: CGPoint, now: Instant) {
        self.moved(point);
        let Some(held) = self.held.take() else {
            return;
        };
        let release = Press::Up {
            pressed_at: held.at,
            at: now,
            is_click: !held.is_drag,
        };
        if !self.send(release) {
            // Without its release, the press is lost as well.
            self.shared.overflow.include(held.at, now);
        }
    }

    /// macOS stopped delivering events some time after `last_working`.
    fn interrupted(&self, last_working: Instant, now: Instant) {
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
    queue: &Receiver<Press>,
    mut look: impl FnMut(CGPoint, Option<u32>) -> Found,
    mut handler: impl FnMut(Input),
) {
    loop {
        let next = match queue.try_recv() {
            Ok(press) => Ok(press),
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
            Ok(Press::Down { at, point, window }) => {
                shared.waiting.take(at);
                handler(Input::Down {
                    at,
                    look: &mut || look(point, window),
                });
            }
            Ok(Press::Up {
                pressed_at,
                at,
                is_click,
            }) => handler(Input::Up {
                pressed_at,
                at,
                is_click,
            }),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Observes clicks until it is dropped. Create it only once the user has started recording.
pub struct Observer(Arc<Shared>);

impl Observer {
    /// Looks up clicks in the selected windows. `handler` decides whether each may be looked at.
    pub fn start(selection: Selection, mut handler: Handler) -> Self {
        let shared = Arc::new(Shared::new());
        let (sender, queue) = sync_channel(QUEUE);
        let callback_shared = shared.clone();
        thread::spawn(move || {
            tap(&Callback {
                shared: callback_shared,
                queue: sender,
                held: Cell::new(None),
            });
        });
        let worker_shared = shared.clone();
        thread::spawn(move || {
            let mut guard = Guard::new(selection);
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

    /// Tells when the oldest press was that has not been passed on, or is being passed on now.
    /// Never waits, and also works after the observer is dropped.
    pub fn waiting(&self) -> impl Fn() -> Option<Instant> + Send + 'static {
        let shared = self.0.clone();
        move || shared.waiting.oldest()
    }

    /// What would be lost if observing ended now: what was missed but not passed on yet, and
    /// presses that are still waiting to be looked at. Never waits.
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
            held: Cell::new(None),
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
            let pressed_at = Instant::now();
            callback.down(start, Some(3), pressed_at);
            let end = path.last().copied().unwrap_or(start);
            for to in path {
                callback.moved(to);
            }
            let at = Instant::now();
            callback.up(end, at);
            assert!(matches!(queue.recv(), Ok(Press::Down { .. })));
            assert_eq!(
                queue.recv(),
                Ok(Press::Up {
                    pressed_at,
                    at,
                    is_click: expected
                }),
                "{end:?}"
            );
        }
        // Released without a press that was seen.
        callback.up(start, Instant::now());
        assert!(queue.try_recv().is_err());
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
                    Input::Up { is_click: true, .. } => "click",
                    Input::Up {
                        is_click: false, ..
                    } => "drag",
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
        callback.down(start, None, Instant::now());
        // The release does not fit.
        callback.up(start, Instant::now());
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
        callback.down(here, None, at(1));
        callback.up(here, at(2));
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
            |_, _| Found::Elsewhere,
            |input| match input {
                Input::Down { at: pressed, .. } if pressed == at(1) => {
                    seen.push(("down", at(1), at(1)));
                    with(&|callback| {
                        // Takes the last place, so that the end of the drag does not fit, and
                        // neither does the next press.
                        callback.down(here, None, at(3));
                        callback.up(point(90.0, 1.0), at(4));
                        callback.down(here, None, at(5));
                    });
                }
                Input::Down { at: pressed, .. } => {
                    seen.push(("down", pressed, pressed));
                    // Ends the loop once the queue is empty.
                    drop(callback.take());
                }
                Input::Up {
                    pressed_at,
                    is_click,
                    ..
                } => {
                    assert!(is_click);
                    seen.push(("click", pressed_at, pressed_at));
                    // There is room for this one, but not for the press it belongs to.
                    with(&|callback| callback.up(here, at(6)));
                }
                Input::Missed(missed) => seen.push(("missed", missed.from, missed.until)),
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
        callback.down(point(1.0, 1.0), None, at(10));
        callback.interrupted(at(50), at(90));
        assert_eq!(callback.shared.outage.take(), Some((at(10), at(90))));
        // Its release, if it comes after all.
        callback.up(point(1.0, 1.0), at(95));
        assert!(matches!(queue.try_recv(), Ok(Press::Down { .. })));
        assert!(queue.try_recv().is_err());
    }

    #[test]
    fn presses_not_dealt_with_are_known_at_any_moment() {
        let (callback, queue) = callback(5);
        let shared = callback.shared.clone();
        let observer = Observer(shared.clone());
        assert_eq!(observer.unfinished(), []);
        let first = Instant::now();
        callback.down(point(1.0, 1.0), None, first);
        let since_first = || {
            let unfinished = observer.unfinished();
            assert!(
                matches!(unfinished[..], [Missed { from, cause: IncompleteCause::NotInTime, .. }]
                    if from == first),
                "{unfinished:?}"
            );
        };
        since_first();
        callback.down(point(1.0, 1.0), None, first + Duration::from_millis(1));
        let callback = Cell::new(Some(callback));
        let mut looked = 0;
        work(
            &shared,
            &queue,
            |_, _| Found::Elsewhere,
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
            span.include(at(ms), at(ms));
        }
        assert_eq!(span.take(), Some((at(10), at(30))));
        assert_eq!(span.take(), None);
        span.include(at(40), at(40));
        assert_eq!(span.take(), Some((at(40), at(40))));
    }
}
