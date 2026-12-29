//! How long the input callback takes, for `scripts/baseline`. The events are only made in memory
//! and handed to the callback. None is posted to macOS, so this needs no permission.

use std::hint::black_box;

use super::*;

const INTERACTIONS: usize = 1000;
/// Between two events of a drag or scroll, as a display with 120 Hz has them.
const APART: u64 = 8_000_000;
const PARTS: usize = 60;

fn event(kind: CGEventType, x: f64) -> CFRetained<CGEvent> {
    let event = CGEvent::new(None).unwrap();
    let made = Some(&*event);
    CGEvent::set_type(made, kind);
    CGEvent::set_location(made, CGPoint { x, y: 100.0 });
    let window = CGEventField::MouseEventWindowUnderMousePointerThatCanHandleThisEvent;
    CGEvent::set_integer_value_field(made, window, 7);
    CGEvent::set_integer_value_field(made, CGEventField::MouseEventClickState, 1);
    let scrolled = CGEventField::ScrollWheelEventPointDeltaAxis1;
    CGEvent::set_integer_value_field(made, scrolled, -9);
    event
}

/// The events of one click, right-click, drag or scroll.
fn gesture(index: usize) -> Vec<CFRetained<CGEvent>> {
    use CGEventType as Kind;
    let along = |kind: CGEventType| (0..PARTS).map(move |part| event(kind, part as f64 * 3.0));
    match index % 4 {
        0 => vec![
            event(Kind::LeftMouseDown, 0.0),
            event(Kind::LeftMouseUp, 0.0),
        ],
        1 => vec![
            event(Kind::RightMouseDown, 0.0),
            event(Kind::RightMouseUp, 0.0),
        ],
        2 => [event(Kind::LeftMouseDown, 0.0)]
            .into_iter()
            .chain(along(Kind::LeftMouseDragged))
            .chain([event(Kind::LeftMouseUp, 180.0)])
            .collect(),
        _ => along(Kind::ScrollWheel).collect(),
    }
}

#[test]
#[ignore = "a measurement, run by scripts/baseline"]
fn measures_the_input_callback() {
    let shared = Arc::new(Shared::new());
    let (sender, queue) = sync_channel(QUEUE);
    let callback = Callback::new(shared.clone(), sender);
    let context = (&raw const callback).cast_mut().cast::<c_void>();
    let mut times = Vec::new();
    let mut queued = [0; 4];
    for index in 0..INTERACTIONS {
        let events = gesture(index);
        // As if they had just happened one after the other.
        let first = uptime() - events.len() as u64 * APART;
        for (part, event) in events.iter().enumerate() {
            CGEvent::set_timestamp(Some(event), first + part as u64 * APART);
            let kind = CGEvent::r#type(Some(event));
            let event = NonNull::from(&**event);
            let start = Instant::now();
            // SAFETY: the event and the callback are valid, and the proxy is not used.
            black_box(unsafe { received(std::ptr::null_mut(), kind, event, context) });
            times.push(start.elapsed());
        }
        callback.end_scroll();
        // What the second thread does. It must not be what fills the queue.
        queued[index % 4] += queue.try_iter().count();
    }
    assert!(shared.overflow.take().is_none(), "nothing was dropped");
    let each = INTERACTIONS / 4;
    assert_eq!(queued[..2], [each * 2; 2], "a press and a release each");
    assert!(queued[2] > each * 10, "drags were followed: {queued:?}");
    assert!(queued[3] > each * 10, "scrolls were followed: {queued:?}");

    times.sort();
    let micros = |time: Duration| time.as_secs_f64() * 1e6;
    let at = |share: usize| micros(times[(times.len() - 1) * share / 100]);
    println!(
        "\n| Input callback, {} events | {:.2} µs median, {:.2} µs p95, {:.2} µs p99, {:.1} µs longest |",
        times.len(),
        at(50),
        at(95),
        at(99),
        at(100),
    );
}
