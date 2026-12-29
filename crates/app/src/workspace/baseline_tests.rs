//! A long recording made up of many interactions, through the real recording, storage and review.
//! Only macOS and the clock are stood in for. A short one is a test like any other; the long one is
//! the measurement of `scripts/baseline`.

use std::{
    collections::HashSet,
    fs,
    sync::Arc,
    time::{Duration, Instant},
};

use demonstral_engine::{
    Action, Bounds as Area, Button, Extent, Image, ItemKind, Label, LabelSource, Place, ScreenArea,
    ScreenPoint, SecureFieldCheck, SessionState, Target,
};
use demonstral_model::StepId;
use demonstral_platform::{Focused, Found, Input};
use demonstral_storage::{Session, SessionId, SessionStore};
use gpui::{
    AnyWindowHandle, HeadlessAppContext, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, PlatformInput, Point as At, TestAppContext, WindowHandle, point, size,
};
use gpui_platform_apple::AppleTextSystem;

use super::{recording_tests::Test, *};
use crate::{
    assets::{BrandAssets, fonts},
    review::Review,
    system::fake::{FakeMac, services, window},
};

/// From one interaction to the next, in milliseconds.
const SLOT: u64 = 4000;
/// From the start of a block to its first interaction, so that there is an image from before.
const LEAD: u64 = 1500;
/// A selection that takes longer has to be written down as an issue.
const SLOW: Duration = Duration::from_millis(200);
/// In a corner of what the window shows while nothing is done. No stored image may have it.
const IDLE_MARK: [u8; 4] = [255, 0, 255, 255];

/// Blocks of interactions, each followed by a long time without any.
struct Plan {
    blocks: usize,
    /// In each block.
    interactions: usize,
    /// How long a block takes, with the idle time after it.
    block_ms: u64,
    /// Of the windows, in pixels.
    size: (u32, u32),
}

/// 1,000 interactions in two hours, of which 53 minutes are ten idle periods.
const LONG: Plan = Plan {
    blocks: 10,
    interactions: 100,
    block_ms: 720_000,
    size: (1280, 960),
};

/// One of each kind and more, for every run of the tests.
const SHORT: Plan = Plan {
    blocks: 2,
    interactions: 20,
    block_ms: 120_000,
    size: (128, 96),
};

impl Plan {
    fn count(&self) -> usize {
        self.blocks * self.interactions
    }

    fn end_ms(&self) -> u64 {
        self.blocks as u64 * self.block_ms
    }

    fn starts_at(&self, index: usize) -> u64 {
        let (block, place) = (index / self.interactions, index % self.interactions);
        block as u64 * self.block_ms + LEAD + place as u64 * SLOT
    }

    /// When nothing is done any more in a block, and when the next one begins.
    fn idle(&self, block: usize) -> (u64, u64) {
        let start = block as u64 * self.block_ms;
        let busy = LEAD + self.interactions as u64 * SLOT;
        (start + busy, start + self.block_ms)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Click,
    /// On a control that Accessibility says nothing about.
    UnknownClick,
    /// Changes nothing in the window.
    IdleClick,
    DoubleClick,
    RightClick,
    Scroll,
    Drag,
    Focus,
    TextEntry,
    Checkpoint,
    WindowChange,
}

/// Repeated until there are enough.
const MIX: [Kind; 20] = [
    Kind::Click,
    Kind::Scroll,
    Kind::DoubleClick,
    Kind::Click,
    Kind::Drag,
    Kind::TextEntry,
    Kind::Click,
    Kind::RightClick,
    Kind::Focus,
    Kind::Scroll,
    Kind::WindowChange,
    Kind::Click,
    Kind::UnknownClick,
    Kind::Checkpoint,
    Kind::DoubleClick,
    Kind::IdleClick,
    Kind::Scroll,
    Kind::Drag,
    Kind::RightClick,
    Kind::Click,
];

fn kind(index: usize) -> Kind {
    MIX[index % MIX.len()]
}

/// Different for each, to tell whether they are still in order.
fn label(index: usize) -> String {
    format!("Item {index:04}")
}

/// A made-up window: a sidebar and lines of what could be text, in part different for each `seed`.
fn picture(size: (u32, u32), seed: usize, is_idle: bool) -> Arc<Vec<u8>> {
    let (width, height) = size;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (line, letter) = (y / 24, x / 10);
            let is_new = (height / 3..height / 2).contains(&y);
            let varied = if is_new { seed as u32 + 1 } else { 0 };
            // Any mixing will do that is the same each time.
            let mix = (line * 7919 + letter * 104_729 + varied * 1_299_709)
                .wrapping_mul(2_654_435_761)
                .rotate_left(13);
            let is_inked = y % 24 > 6 && x % 10 < 8 && mix % 7 != 0;
            let is_stroke = is_inked && (mix >> ((x % 10 / 2) + (y % 24 / 4) * 4)) & 1 == 1;
            let shade = match () {
                () if x < width / 5 => 225,
                () if is_stroke => 50,
                () => 248,
            };
            pixels.extend([shade, shade, shade, 255]);
        }
    }
    if is_idle {
        pixels[..4].copy_from_slice(&IDLE_MARK);
    }
    Arc::new(pixels)
}

fn target(index: usize) -> Target {
    Target::Accessibility {
        role: "AXButton".into(),
        label: Some(Label {
            text: label(index),
            source: Some(LabelSource::Title),
        }),
        bounds: Some(Area {
            x: 20.,
            y: 40.,
            width: 80.,
            height: 30.,
        }),
    }
}

/// Makes the recording, as fast as the simulated clock allows.
struct Performer<'a> {
    test: &'a Test,
    plan: &'a Plan,
    started: Instant,
    /// The window in use.
    window: u32,
}

impl Performer<'_> {
    fn wait_until(&self, ms: u64) {
        let now = self.test.now().duration_since(self.started).as_millis() as u64;
        self.test.wait(ms.checked_sub(now).expect("it is on time"));
    }

    fn show(&self, seed: usize, is_idle: bool) {
        self.test.mac.state().picture = Some(picture(self.plan.size, seed, is_idle));
    }

    fn found(&self, target: Target) -> Found {
        let area = ScreenArea {
            origin: ScreenPoint { x: 1., y: 50. },
            width: 400.,
            height: 300.,
        };
        Found::Inside {
            window: self.window,
            title: Some(format!("Synthetic {}", self.window)),
            target,
            place: Place {
                window: area,
                began_in: area,
            },
        }
    }

    fn click(&self, target: Target, button: Button, is_second: bool) {
        let at = self.test.now();
        self.test.mac.input(Input::Down {
            at,
            point: ScreenPoint { x: 31., y: 100. },
            button,
            is_second,
            look: &mut || self.found(target.clone()),
        });
        self.test.mac.input(Input::Up {
            pressed_at: at,
            at,
            open_until: at + Duration::from_millis(500),
        });
        self.test.main.run_until_parked();
    }

    fn drag(&self, index: usize) {
        let pressed_at = self.test.now();
        self.test.mac.input(Input::Down {
            at: pressed_at,
            point: ScreenPoint { x: 31., y: 100. },
            button: Button::Main,
            is_second: false,
            look: &mut || self.found(target(index)),
        });
        for part in 1..=80 {
            self.test.wait(10);
            let along = f64::from(part);
            self.test.mac.input(Input::Dragged {
                pressed_at,
                at: self.test.now(),
                point: ScreenPoint {
                    x: 31. + along * 3.,
                    y: 100. + (along / 6.).sin() * 40.,
                },
            });
        }
        let at = self.test.now();
        self.test.mac.input(Input::Up {
            pressed_at,
            at,
            open_until: at,
        });
        self.test.main.run_until_parked();
    }

    fn scroll(&self, index: usize) {
        for part in 0..20 {
            let from = self.test.now();
            self.test.wait(25);
            self.test.mac.input(Input::Scrolled {
                from,
                until: self.test.now(),
                extent: Extent::new(0., 12.),
                is_new: part == 0,
                look: &mut || self.found(target(index)),
            });
        }
    }

    fn focus(&self, index: usize, is_text_entry: bool) {
        self.test.mac.state().focused = Focused::Moved {
            at: self.test.now(),
            window: self.window,
            title: Some(format!("Synthetic {}", self.window)),
            target: target(index),
            is_text_entry,
            is_arrival: false,
        };
    }

    fn perform(&mut self, index: usize, cx: &mut TestAppContext) {
        self.wait_until(self.plan.starts_at(index));
        match kind(index) {
            Kind::Click | Kind::IdleClick => self.click(target(index), Button::Main, false),
            Kind::UnknownClick => {
                let unknown = Target::Fallback {
                    at: demonstral_engine::Point { x: 30., y: 50. },
                    secure_field_check: SecureFieldCheck::Unavailable,
                };
                self.click(unknown, Button::Main, false);
            }
            Kind::DoubleClick => {
                self.click(target(index), Button::Main, false);
                self.test.wait(150);
                self.click(target(index), Button::Main, true);
            }
            Kind::RightClick => self.click(target(index), Button::Right, false),
            Kind::Scroll => self.scroll(index),
            Kind::Drag => self.drag(index),
            Kind::Focus => self.focus(index, false),
            Kind::TextEntry => self.focus(index, true),
            Kind::Checkpoint => self.test.recorder().update(cx, |recorder, cx| {
                assert!(recorder.checkpoint(&label(index), cx));
            }),
            Kind::WindowChange => {
                self.window = 3 - self.window;
                self.test.mac.state().active = self.window;
            }
        }
        if kind(index) != Kind::IdleClick {
            self.show(index, false);
        }
    }

    /// Nothing is done, but the window goes on changing.
    fn idle(&self, block: usize) {
        let (from, until) = self.plan.idle(block);
        let shots = self.test.mac.state().shots;
        // Out of reach of what was done before and after.
        for (part, ms) in (from + 3000..until - 5000).step_by(30_000).enumerate() {
            self.wait_until(ms);
            self.show(part, true);
        }
        self.wait_until(until - 5000);
        self.show(block * self.plan.interactions, false);
        self.wait_until(until);
        let taken = (self.test.mac.state().shots - shots) as u64;
        assert!(taken > (until - from) / 1000, "it was watched: {taken}");
    }
}

/// Records everything in `plan`, with two windows to choose from.
fn record(plan: &Plan, cx: &mut TestAppContext) -> Test {
    let first = window(1, "com.example.first", "First", "Synthetic 1");
    let second = window(2, "com.example.second", "Second", "Synthetic 2");
    let test = Test::started_without_clicks("Baseline", vec![first, second], cx);
    test.mac.state().size = plan.size;
    let mut performer = Performer {
        test: &test,
        plan,
        started: test.now(),
        window: 1,
    };
    performer.show(0, false);
    for block in 0..plan.blocks {
        let first = block * plan.interactions;
        for index in first..first + plan.interactions {
            performer.perform(index, cx);
        }
        performer.idle(block);
    }
    test.stop_without_clicks(cx);
    test
}

/// Every interaction is there once, in the order in which it was made, and at its time.
fn check_order(plan: &Plan, session: &Session) {
    assert_eq!(session.summary.state, SessionState::Review);
    assert_eq!(session.summary.interruption, None);
    assert_eq!(session.journal.incomplete, [], "nothing was missed");
    let events = &session.journal.events;
    assert_eq!(events.len(), plan.count());
    let mut window = 1;
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event.id.0, index as u64 + 1);
        let start = plan.starts_at(index);
        let slot = start..start + SLOT;
        assert!(slot.contains(&event.at_ms), "{index}: {event:?}");
        let made = match (&event.action, kind(index)) {
            (Action::WindowChange(_), Kind::WindowChange) => {
                window = 3 - window;
                None
            }
            (Action::Checkpoint(checkpoint), Kind::Checkpoint) => checkpoint.label.clone(),
            (Action::Click(_), Kind::Click | Kind::IdleClick | Kind::UnknownClick)
            | (Action::DoubleClick(_), Kind::DoubleClick)
            | (Action::RightClick(_), Kind::RightClick)
            | (Action::Scroll(_), Kind::Scroll)
            | (Action::Drag(_), Kind::Drag)
            | (Action::Focus(_), Kind::Focus)
            | (Action::TextEntry(_), Kind::TextEntry) => match event.action.target() {
                Some(Target::Accessibility { label, .. }) => {
                    label.as_ref().map(|label| label.text.clone())
                }
                _ => None,
            },
            (action, kind) => panic!("{index}: {kind:?} became {action:?}"),
        };
        let has_label = !matches!(kind(index), Kind::WindowChange | Kind::UnknownClick);
        assert_eq!(made, has_label.then(|| label(index)));
        assert_eq!(event.action.window().unwrap().number, window, "{index}");
    }
    let steps = session.workflow.steps().iter();
    let sources: Vec<_> = steps.flat_map(|step| step.source_events.clone()).collect();
    let ids: Vec<_> = events.iter().map(|event| event.id).collect();
    assert_eq!(sources, ids, "the steps are in the same order");
}

/// Every stored image is evidence of an interaction close to it, and none shows an idle window.
/// Returns how many there are.
fn check_images(test: &Test, session: &Session) -> usize {
    let mut used = HashSet::new();
    for event in &session.journal.events {
        used.extend(event.assets());
        let end_ms = event.action.end_ms().unwrap_or(event.at_ms);
        let (before, after) = event.action.images().unwrap_or((None, NOTHING));
        for image in before.iter().chain([&after]).filter_map(Image::screenshot) {
            let near = event.at_ms.saturating_sub(1500)..=end_ms + 3000;
            assert!(near.contains(&image.taken_from_ms), "{event:?}");
        }
    }
    let files: Vec<_> = fs::read_dir(test.dir().join("assets"))
        .unwrap()
        .map(|file| file.unwrap().path())
        .collect();
    assert_eq!(files.len(), used.len(), "every file belongs to an event");
    assert_eq!(session.journal.assets.len(), used.len());
    assert!(used.len() > session.journal.events.len() / 2);
    for file in &files {
        let image = image::open(file).unwrap().into_rgba8();
        assert_ne!(image.get_pixel(0, 0).0, IDLE_MARK, "{file:?} is idle");
    }
    files.len()
}

const NOTHING: Image = Image::Unavailable(demonstral_engine::NoImage::NotInTime);

#[gpui::test]
fn a_long_recording_keeps_its_order_and_no_idle_images(cx: &mut TestAppContext) {
    let test = record(&SHORT, cx);
    let session = test.session();
    check_order(&SHORT, &session);
    check_images(&test, &session);
}

/// The app with real text and a real renderer, showing one recording.
struct Screen {
    cx: HeadlessAppContext,
    window: WindowHandle<Workspace>,
    review: Entity<Review>,
}

impl Screen {
    /// Also returns how long it took until the first step was drawn.
    fn open(root: &std::path::Path, id: SessionId) -> (Self, Duration) {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(BrandAssets),
            gpui_platform::current_headless_renderer,
        );
        cx.allow_parking();
        cx.update(|cx| {
            cx.text_system().add_fonts(fonts()).unwrap();
            crate::bind_keys(cx);
        });
        let services = services(root, Arc::new(FakeMac::default()));
        let window = cx
            .open_window(size(px(1280.), px(800.)), |window, cx| {
                cx.new(|cx| Workspace::new(services, window, cx))
            })
            .unwrap();
        draw(&mut cx, window.into());
        let start = Instant::now();
        cx.update_window(window.into(), |workspace, window, cx| {
            let workspace = workspace.downcast::<Workspace>().unwrap();
            workspace.update(cx, |workspace, cx| workspace.show_session(id, window, cx));
        })
        .unwrap();
        draw(&mut cx, window.into());
        let opened = start.elapsed();
        let review = cx
            .read_window(&window, |workspace, cx| workspace.read(cx).review(cx))
            .unwrap()
            .expect("the review is open");
        let mut screen = Self { cx, window, review };
        let track = screen.read(|review| review.track_focus().clone());
        screen
            .cx
            .update_window(window.into(), |_, window, cx| window.focus(&track, cx))
            .unwrap();
        draw(&mut screen.cx, window.into());
        (screen, opened)
    }

    fn read<R>(&self, read: impl FnOnce(&Review) -> R) -> R {
        self.cx.read_entity(&self.review, |review, _| read(review))
    }

    /// Does something, and returns how long it takes until the step and its images are drawn.
    fn time(&mut self, act: impl FnOnce(&mut Window, &mut App)) -> Duration {
        let start = Instant::now();
        self.cx
            .update_window(self.window.into(), |_, window, cx| act(window, cx))
            .unwrap();
        draw(&mut self.cx, self.window.into());
        start.elapsed()
    }

    fn press(&mut self, key: &'static str) -> Duration {
        let key = Keystroke::parse(key).unwrap();
        self.time(|window, cx| {
            window.dispatch_keystroke(key, cx);
        })
    }

    fn click(&mut self, position: At<Pixels>) -> Duration {
        self.time(|window, cx| {
            let down = MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            };
            window.dispatch_event(PlatformInput::MouseDown(down), cx);
            let up = MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
            };
            window.dispatch_event(PlatformInput::MouseUp(up), cx);
        })
    }

    fn selected(&self) -> StepId {
        self.read(Review::selected_step).expect("a step is shown")
    }
}

/// Finishes all work, including reading images, and has the GPU draw the result.
fn draw(cx: &mut HeadlessAppContext, window: AnyWindowHandle) {
    cx.run_until_parked();
    assert!(cx.capture_screenshot(window).unwrap().width() > 0);
}

/// A row of the report.
fn report(what: &str, mut times: Vec<Duration>) {
    times.sort();
    let ms = |time: Duration| time.as_secs_f64() * 1e3;
    let at = |share: usize| ms(times[(times.len() - 1) * share / 100]);
    println!(
        "| {what}, {} times | {:.1} ms median, {:.1} ms p95, {:.1} ms longest |",
        times.len(),
        at(50),
        at(95),
        at(100),
    );
    let slow = times.iter().filter(|time| **time > SLOW).count();
    if slow > 0 {
        println!("ISSUE: {what}: {slow} of {} took over 200 ms", times.len());
    }
}

#[gpui::test]
#[ignore = "a measurement that needs a GPU, run by scripts/baseline"]
fn measures_a_long_recording(cx: &mut TestAppContext) {
    let plan = &LONG;
    let start = Instant::now();
    let test = record(plan, cx);
    let made = start.elapsed();
    let session = test.session();
    check_order(plan, &session);
    let images = check_images(&test, &session);
    println!(
        "\n{} interactions in order over {} simulated minutes, no idle images, made in {:.0} s",
        plan.count(),
        plan.end_ms() / 60_000,
        made.as_secs_f64()
    );

    let root = test.dir().parent().unwrap().to_owned();
    let store = SessionStore::new(&root);
    let id = store.list().unwrap()[0].id;
    let megabytes = |bytes: u64| bytes as f64 / 1e6;
    let length = |name: &str| megabytes(fs::metadata(test.dir().join(name)).unwrap().len());
    println!(
        "| Storage, all files of the session | {:.1} MB |",
        megabytes(store.size(id).unwrap())
    );
    println!(
        "| Storage, journal and workflow | {:.2} MB and {:.2} MB |",
        length("journal.jsonl"),
        length("workflow.json")
    );
    println!(
        "| Storage, screenshots | {images} files of {} by {} pixels |",
        plan.size.0, plan.size.1
    );

    let mut loads = Vec::new();
    for _ in 0..20 {
        let start = Instant::now();
        store.open(id).unwrap();
        loads.push(start.elapsed());
    }
    report("Session load, reading the files", loads);
    let mut opened = Vec::new();
    for _ in 0..5 {
        opened.push(Screen::open(&root, id).1);
    }
    report("Session load, until the first step is drawn", opened);

    let (mut screen, _) = Screen::open(&root, id);
    let steps: Vec<_> = session
        .workflow
        .steps()
        .iter()
        .map(|step| step.id)
        .collect();
    let marks = screen.read(|review| review.recorded_time().items().len());
    let idle = screen.read(|review| {
        let items = review.recorded_time().items().iter();
        items.filter(|item| item.kind == ItemKind::Idle).count()
    });
    assert_eq!(idle, plan.blocks, "each idle period is on the timeline");

    // Through everything on the timeline with the keyboard, and back to the start.
    screen.press("home");
    let mut seen = vec![screen.selected()];
    let mut times = Vec::new();
    for _ in 0..marks {
        times.push(screen.press("right"));
        if *seen.last().unwrap() != screen.selected() {
            seen.push(screen.selected());
        }
    }
    assert_eq!(seen, steps, "each step was reached, in order");
    times.push(screen.press("home"));
    assert_eq!(screen.selected(), steps[0]);
    times.push(screen.press("end"));
    assert_eq!(Some(&screen.selected()), steps.last());
    report("Timeline selection, arrow keys, Home and End", times);

    // All over the track with the mouse, far from one place to the next.
    let track = screen.read(Review::track_on_screen);
    let mut times = Vec::new();
    for index in 0..200 {
        let share = (index * 77 % 200) as f32 / 200.;
        times.push(screen.click(point(
            track.left() + track.size.width * share,
            track.top() + px(14.),
        )));
        let wanted = f64::from(share) * plan.end_ms() as f64;
        let shown = screen.read(Review::position_ms) as f64;
        // As far as a mark can be from the pointer.
        let reach = 7. / f64::from(f32::from(track.size.width)) * plan.end_ms() as f64;
        assert!((shown - wanted).abs() <= reach, "{wanted} {shown}");
    }
    report("Timeline selection, click on the track", times);
}
