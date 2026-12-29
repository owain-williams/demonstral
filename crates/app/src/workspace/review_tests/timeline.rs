//! The timeline and playing a recording back.

use demonstral_engine::{
    Incomplete, IncompleteCause, ItemKind, PauseReason, SuspendReason, WindowUsed,
};
use demonstral_model::StepId;
use gpui::{Bounds as Place, Point as At, ScrollDelta, ScrollEvent};

use super::*;
use crate::review::{Review, TICK};

fn checkpoint(recording: &mut Recording, at_ms: u64) {
    let action = Action::Checkpoint(Box::default());
    recording.append(at_ms, action, Vec::new()).unwrap();
}

/// A minute with one of everything: clicks at 1 and 21 seconds, a window change at 22, a manual
/// pause from 24 to 34, a checkpoint at 36, missed input from 38 to 40 and a click at 41.
fn varied() -> Fixture {
    Fixture::new(|recording| {
        click_button(recording, 1000, ScreenPoint { x: 0., y: 0. }, 1.);
        let none = Image::Unavailable(NoImage::NotInTime);
        record_click(recording, 21_000, button(), none, none);
        let window = WindowContext {
            app: Some("Preview".into()),
            title: None,
            number: 2,
        };
        let change = Action::WindowChange(Box::new(WindowUsed { window }));
        recording.append(22_000, change, Vec::new()).unwrap();
        recording.transition(SessionAction::Pause, 24_000).unwrap();
        recording.transition(SessionAction::Resume, 34_000).unwrap();
        checkpoint(recording, 36_000);
        recording
            .mark_incomplete(Incomplete {
                start_ms: 38_000,
                end_ms: 40_000,
                cause: IncompleteCause::QueueFull,
            })
            .unwrap();
        record_click(recording, 41_000, button(), none, none);
    })
}

fn review(workspace: &Entity<Workspace>, cx: &VisualTestContext) -> Entity<Review> {
    workspace.read_with(cx, |workspace, cx| workspace.review(cx).unwrap())
}

fn position(review: &Entity<Review>, cx: &VisualTestContext) -> u64 {
    review.read_with(cx, |review, _| review.position_ms())
}

fn moment(review: &Entity<Review>, cx: &VisualTestContext) -> String {
    review.read_with(cx, |review, _| review.moment_shown())
}

fn selected(review: &Entity<Review>, cx: &VisualTestContext) -> Option<StepId> {
    review.read_with(cx, |review, _| review.selected_step())
}

fn is_playing(review: &Entity<Review>, cx: &VisualTestContext) -> bool {
    review.read_with(cx, |review, _| review.is_playing())
}

/// Where a time is on the track, among the events or the stretches.
fn place(share: f32, is_event: bool, cx: &mut VisualTestContext) -> At<Pixels> {
    let track: Place<Pixels> = cx.debug_bounds("timeline-track").unwrap();
    // The room at either end.
    let (left, width) = (track.left() + px(8.), track.size.width - px(16.));
    let down = if is_event { 14. } else { 35. };
    gpui::point(left + width * share, track.top() + px(down))
}

fn click_at(seconds: f32, is_event: bool, cx: &mut VisualTestContext) {
    let at = place(seconds / 60., is_event, cx);
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

/// Lets time pass as it does on a screen, and returns the steps shown, in order.
fn play_for(
    review: &Entity<Review>,
    time: Duration,
    cx: &mut VisualTestContext,
) -> Vec<Option<StepId>> {
    let mut shown = vec![selected(review, cx)];
    for _ in 0..time.as_millis() / TICK.as_millis() {
        cx.executor().advance_clock(TICK);
        cx.run_until_parked();
        let now = selected(review, cx);
        if shown.last() != Some(&now) {
            shown.push(now);
        }
    }
    shown
}

fn ids(fixture: &Fixture) -> Vec<StepId> {
    let workflow = fixture.workflow();
    workflow.steps().iter().map(|step| step.id).collect()
}

#[gpui::test]
fn everything_is_at_its_recorded_time(cx: &mut TestAppContext) {
    let fixture = varied();
    let (workspace, cx) = fixture.open(cx);
    let review = review(&workspace, cx);
    let stretches = review.read_with(cx, |review, _| {
        let recorded = review.recorded_time();
        assert_eq!(recorded.end_ms(), 60_000);
        let items = recorded.items().iter();
        items
            .filter(|item| !matches!(item.kind, ItemKind::Event(_)))
            .map(|item| (item.kind, item.start_ms, item.end_ms))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        stretches,
        [
            (ItemKind::Idle, 1000, 21_000),
            (ItemKind::Pause(PauseReason::Manual), 24_000, 34_000),
            (
                ItemKind::Incomplete(IncompleteCause::QueueFull),
                38_000,
                40_000
            ),
            (ItemKind::Idle, 41_000, 60_000),
        ]
    );
    for shown in [
        "step",
        "checkpoint",
        "window",
        "incomplete",
        "idle",
        "pause",
        "missed",
    ] {
        let shown: &'static str = format!("legend-{shown}").leak();
        assert!(is_shown(shown, cx), "{shown}");
    }
    assert!(!is_shown("legend-interrupted", cx));

    // It is below the panes, and leaves them their room.
    let timeline = cx.debug_bounds("pane-timeline").unwrap();
    for pane in ["pane-steps", "pane-evidence", "pane-details"] {
        assert!(cx.debug_bounds(pane).unwrap().bottom() < timeline.top());
    }
}

#[gpui::test]
fn choosing_something_on_the_timeline_shows_its_step(cx: &mut TestAppContext) {
    let fixture = varied();
    let steps = ids(&fixture);
    let (workspace, cx) = fixture.open(cx);
    let review = review(&workspace, cx);
    assert_eq!(position(&review, cx), 1000);
    assert!(moment(&review, cx).starts_with("step-001: Click, “Approve”"));
    // It did not settle.
    assert!(moment(&review, cx).contains("Incomplete evidence: After image did not settle"));
    assert!(is_shown("image-before", cx));

    // Close to a mark is enough, and goes exactly there.
    click_at(41.2, true, cx);
    assert_eq!(position(&review, cx), 41_000);
    assert_eq!(selected(&review, cx), Some(steps[4]));
    assert!(is_shown("no-image-before", cx));
    assert!(moment(&review, cx).contains("Before image unavailable: none was taken close enough"));
    click_at(22., true, cx);
    assert_eq!(selected(&review, cx), Some(steps[2]));
    assert!(moment(&review, cx).starts_with("step-003: Window change, Preview"));

    // A stretch belongs to the step before it, and says what it was.
    click_at(10., false, cx);
    assert_eq!(selected(&review, cx), Some(steps[0]));
    let idle = "Idle: no interaction recorded for 0:20, 0:01.0 to 0:21.0";
    assert!(moment(&review, cx).contains(idle));
    assert!(moment(&review, cx).starts_with("After step-001"));
    click_at(30., false, cx);
    assert!(moment(&review, cx).contains("Paused by you for 0:10"));
    click_at(39., false, cx);
    assert!(moment(&review, cx).contains("because too much happened at once"));
    assert_eq!(selected(&review, cx), Some(steps[3]));

    // The other way round, a step of the list moves the timeline.
    click("step-1", cx);
    assert_eq!(position(&review, cx), 21_000);
}

#[gpui::test]
fn dragging_along_the_timeline_follows_the_pointer(cx: &mut TestAppContext) {
    let fixture = varied();
    let steps = ids(&fixture);
    let (workspace, cx) = fixture.open(cx);
    let review = review(&workspace, cx);
    let start = place(0., true, cx);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(position(&review, cx), 0);
    // Nothing had happened yet, so it shows what comes first.
    assert_eq!(selected(&review, cx), Some(steps[0]));
    assert!(moment(&review, cx).starts_with("Before the first recorded step"));
    for (seconds, step) in [(15., 0), (23., 2), (37., 3), (50., 4), (21.5, 1)] {
        let mut at = place(seconds / 60., true, cx);
        // The pointer can leave the track.
        at.y -= px(300.);
        cx.simulate_mouse_move(at, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(selected(&review, cx), Some(steps[step]), "{seconds}");
        let off = position(&review, cx).abs_diff((seconds * 1000.) as u64);
        assert!(off < 60, "{seconds}: {off}");
    }
    let end = place(2., true, cx);
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    assert_eq!(position(&review, cx), 60_000);
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(start, None, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(position(&review, cx), 60_000);
}

#[gpui::test]
fn the_timeline_works_from_the_keyboard(cx: &mut TestAppContext) {
    let fixture = varied();
    let (workspace, cx) = fixture.open(cx);
    let review = review(&workspace, cx);
    click_at(0., true, cx);
    let mut seen = Vec::new();
    for _ in 0..10 {
        press("right", cx);
        seen.push(position(&review, cx) / 1000);
    }
    assert_eq!(seen, [1, 1, 21, 22, 24, 36, 38, 41, 41, 60]);
    press("home", cx);
    assert_eq!(position(&review, cx), 0);
    press("end", cx);
    press("left", cx);
    assert_eq!(position(&review, cx), 41_000);
    press("shift-left", cx);
    assert_eq!(position(&review, cx), 40_000);
    press("shift-right", cx);
    press("shift-right", cx);
    assert_eq!(position(&review, cx), 42_000);
    press("space", cx);
    assert!(is_playing(&review, cx));
    press("space", cx);
    assert!(!is_playing(&review, cx));
}

#[gpui::test]
fn playing_follows_the_recording_at_every_speed_whatever_the_order_of_the_guide(
    cx: &mut TestAppContext,
) {
    let fixture = Fixture::three_clicks();
    let recorded = ids(&fixture);
    let mut workflow = fixture.workflow();
    assert!(workflow.move_step(recorded[2], 0));
    fixture.store.save_workflow(fixture.id, &workflow).unwrap();
    let journal = fixture.journal();
    let mac = Arc::new(FakeMac::default());
    let (workspace, cx) = fixture.open_on(mac.clone(), cx);
    let review = review(&workspace, cx);
    assert!(is_shown("playback-label", cx));

    let [first, second, third] = [recorded[0], recorded[1], recorded[2]].map(Some);
    for (speed, factor) in [
        ("speed-0.5x", 0.5),
        ("speed-1x", 1.),
        ("speed-2x", 2.),
        ("speed-4x", 4.),
    ] {
        click(speed, cx);
        click_at(0., true, cx);
        click("play", cx);
        assert!(is_playing(&review, cx));
        let shown = play_for(&review, Duration::from_secs_f64(2.4 / factor), cx);
        assert_eq!(shown, [first, second], "{speed}");
        let off = position(&review, cx).abs_diff(2400);
        assert!(off <= 200, "{speed}: {off}");
        let shown = play_for(&review, Duration::from_secs_f64(1.6 / factor), cx);
        assert_eq!(shown, [second, third], "{speed}");
        click("play", cx);
        assert!(!is_playing(&review, cx));
        let stopped = position(&review, cx);
        play_for(&review, Duration::from_secs(1), cx);
        assert_eq!(position(&review, cx), stopped);
    }
    // Neither what was recorded nor the order of the guide is any different.
    assert_eq!(fixture.journal(), journal);
    assert_eq!(fixture.workflow(), workflow);
    // Nothing is observed or recorded either.
    let state = mac.state();
    assert!(state.watched.is_empty() && state.shots == 0 && state.looks == 0);
}

#[gpui::test]
fn skipping_idle_time_makes_only_playing_shorter(cx: &mut TestAppContext) {
    let fixture = varied();
    let journal = fixture.journal();
    let (workspace, cx) = fixture.open(cx);
    let review = review(&workspace, cx);
    let before = review.read_with(cx, |review, _| review.recorded_time().clone());
    click("speed-4x", cx);
    let mut times = Vec::new();
    for skips in [false, true] {
        if skips {
            click("skip-idle", cx);
        }
        // Also starts again from the beginning once it is at the end.
        click_at(if skips { 60. } else { 0. }, true, cx);
        click("play", cx);
        let mut ticks = 0;
        let mut shown = Vec::new();
        while is_playing(&review, cx) {
            ticks += 1;
            assert!(ticks < 1000);
            shown.extend(play_for(&review, TICK, cx));
        }
        shown.dedup();
        assert_eq!(
            shown,
            ids(&fixture).into_iter().map(Some).collect::<Vec<_>>()
        );
        assert_eq!(position(&review, cx), 60_000);
        times.push(ticks as f64 * TICK.as_secs_f64() * 4.);
    }
    assert!((times[0] - 60.).abs() < 0.5, "{times:?}");
    // Of the two idle stretches and the pause, a second each is left.
    assert!((times[1] - 14.).abs() < 0.5, "{times:?}");
    let after = review.read_with(cx, |review, _| review.recorded_time().clone());
    assert_eq!(before, after);
    assert_eq!(fixture.journal(), journal);
}

#[gpui::test]
fn playing_never_takes_a_step_away_while_it_is_worked_on(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let steps = ids(&fixture);
    let (workspace, cx) = fixture.open(cx);
    let review = review(&workspace, cx);
    click("play", cx);
    // The step could change just before the click.
    assert!(!is_shown("mark-reviewed", cx));
    click("field-title", cx);
    let shown = play_for(&review, Duration::from_secs(3), cx);
    assert_eq!(shown, [Some(steps[0])]);
    assert!(!is_playing(&review, cx) && is_shown("mark-reviewed", cx));

    click("play", cx);
    click("exclude", cx);
    assert!(!is_playing(&review, cx));
    click("play", cx);
    click("step-2", cx);
    assert!(!is_playing(&review, cx));

    // Marked areas would be lost.
    click("step-0", cx);
    click("redact-before", cx);
    assert!(!is_shown("play", cx));
    click("add-area", cx);
    click_at(3., true, cx);
    assert_eq!(selected(&review, cx), Some(steps[0]));
    assert_eq!(position(&review, cx), 1000);
}

#[gpui::test]
fn a_recording_without_steps_or_with_one_has_a_timeline(cx: &mut TestAppContext) {
    let none = Fixture::new(|_| {});
    let mut first = cx.new_app();
    let (workspace, window) = none.open(&mut first);
    let shown = review(&workspace, window);
    assert!(is_shown("empty", window) && is_shown("timeline-track", window));
    assert!(!is_shown("play", window) && !is_shown("legend-step", window));
    assert!(moment(&shown, window).starts_with("No recorded steps"));
    click_at(30., false, window);
    assert!(moment(&shown, window).contains("no interaction recorded for 1:00"));
    press("space", window);
    assert!(!is_playing(&shown, window));

    let one = Fixture::new(|recording| checkpoint(recording, 0));
    let mut second = cx.new_app();
    let (workspace, window) = one.open(&mut second);
    let shown = review(&workspace, window);
    assert_eq!(selected(&shown, window), Some(ids(&one)[0]));
    click("skip-idle", window);
    click("play", window);
    play_for(&shown, Duration::from_secs(2), window);
    assert!(!is_playing(&shown, window));
    assert_eq!(position(&shown, window), 60_000);
    // Without the step there is nothing left to play.
    click("delete-step", window);
    window.simulate_prompt_answer("Delete step");
    window.run_until_parked();
    assert!(is_shown("timeline-track", window) && !is_shown("play", window));
}

#[gpui::test]
fn an_interrupted_recording_with_a_missing_image_says_so(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = store.create("Book a slot", "").unwrap();
    store.transition(id, SessionAction::MakeReady).unwrap();
    let mut recording = store.start_recording(id).unwrap();
    let origin = ScreenPoint { x: 0., y: 0. };
    let shot = Image::Captured(screenshot(&mut recording, 900, origin, 1., 7));
    record_click(&mut recording, 1000, button(), shot, shot);
    let outside = SessionAction::Suspend(SuspendReason::OutsideScope);
    recording.transition(outside, 3000).unwrap();
    // As a crash leaves it.
    drop(recording);
    let fixture = Fixture { root, store, id };
    fs::remove_file(fixture.dir().join("assets/asset-001.png")).unwrap();

    let (workspace, cx) = fixture.open(cx);
    let review = review(&workspace, cx);
    let shown = moment(&review, cx);
    assert!(
        shown.contains("Before image cannot be shown: its file is missing"),
        "{shown}"
    );
    assert!(is_shown("legend-interrupted", cx) && is_shown("legend-incomplete", cx));
    click("play", cx);
    play_for(&review, Duration::from_secs(4), cx);
    assert!(!is_playing(&review, cx));
    assert_eq!(position(&review, cx), 3000);
    let shown = moment(&review, cx);
    assert!(
        shown.contains("Suspended, because another window was active"),
        "{shown}"
    );
    assert!(shown.contains("Recording was interrupted here"), "{shown}");
}

#[gpui::test]
fn the_timeline_follows_deletions_and_regrouping(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let steps = ids(&fixture);
    let (workspace, cx) = fixture.open(cx);
    let review = review(&workspace, cx);
    // A combined step has more to show.
    cx.simulate_resize(size(px(1280.), px(2600.)));
    click("step-1", cx);
    click("combine-next", cx);
    // Either event shows the step that has both now.
    for (seconds, ms) in [(2., 2000), (3., 3000)] {
        click_at(seconds, true, cx);
        assert_eq!(position(&review, cx), ms);
        assert_eq!(selected(&review, cx), Some(steps[1]));
    }
    click("delete-step", cx);
    cx.simulate_prompt_answer("Delete step");
    cx.run_until_parked();
    assert_eq!(selected(&review, cx), Some(steps[0]));
    assert_eq!(position(&review, cx), 1000);
    let events = review.read_with(cx, |review, _| {
        let items = review.recorded_time().items().iter();
        items
            .filter(|item| matches!(item.kind, ItemKind::Event(_)))
            .count()
    });
    assert_eq!(events, 1);
}

#[gpui::test]
fn hiding_the_timeline_moves_only_if_the_system_allows_motion(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let mac = Arc::new(FakeMac::default());
    let (_, cx) = fixture.open_on(mac.clone(), cx);
    let panes = |cx: &mut VisualTestContext| cx.debug_bounds("pane-steps").unwrap().size.height;
    let open = panes(cx);
    click("toggle-timeline", cx);
    // It is still on its way.
    assert!(is_shown("timeline-body", cx));
    cx.executor().advance_clock(theme::panel_motion());
    cx.run_until_parked();
    assert!(!is_shown("timeline-body", cx) && !is_shown("timeline-track", cx));
    let closed = panes(cx);
    assert!(closed > open + px(60.));
    // Playing is still possible.
    assert!(is_shown("play", cx) && is_shown("timeline-readout", cx));

    mac.state().reduces_motion = true;
    click("toggle-timeline", cx);
    assert_eq!(panes(cx), open);
    click("toggle-timeline", cx);
    assert!(!is_shown("timeline-body", cx));
    assert_eq!(panes(cx), closed);
}

#[gpui::test]
fn a_click_within_missed_input_is_shown_from_when_it_happened(cx: &mut TestAppContext) {
    let fixture = Fixture::new(|recording| {
        checkpoint(recording, 10_000);
        checkpoint(recording, 40_000);
        recording
            .mark_incomplete(Incomplete {
                start_ms: 38_000,
                end_ms: 45_000,
                cause: IncompleteCause::CheckFailed,
            })
            .unwrap();
    });
    let steps = ids(&fixture);
    let (workspace, cx) = fixture.open(cx);
    let review = review(&workspace, cx);
    for (seconds, step) in [(39., 0), (43., 1)] {
        click_at(seconds, false, cx);
        assert_eq!(selected(&review, cx), Some(steps[step]), "{seconds}");
        assert!(moment(&review, cx).contains("Interactions may be missing"));
    }
}

#[gpui::test]
fn a_small_window_stays_at_the_timeline_while_the_step_changes(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let steps = ids(&fixture);
    let (workspace, cx) = fixture.open(cx);
    let review = review(&workspace, cx);
    cx.simulate_resize(size(px(600.), px(500.)));
    cx.run_until_parked();
    let top = |cx: &mut VisualTestContext| cx.debug_bounds("timeline-track").unwrap().top();
    let down = top(cx) - px(300.);
    assert!(down > px(100.), "it is further down the page");
    cx.simulate_event(ScrollEvent {
        position: gpui::point(px(300.), px(300.)),
        delta: ScrollDelta::Pixels(gpui::point(px(0.), -down)),
        ..Default::default()
    });
    cx.run_until_parked();

    let start = place(1. / 60., true, cx);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    let near = |a: Pixels, b: Pixels| (a - b).abs() < px(1.);
    let before = top(cx);
    for (seconds, step) in [(2.5, 1), (10., 2), (1.5, 0)] {
        let at = place(seconds / 60., true, cx);
        cx.simulate_mouse_move(at, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(selected(&review, cx), Some(steps[step]));
        let now = top(cx);
        assert!(near(now, before), "{seconds}: {before:?} to {now:?}");
    }
    cx.simulate_mouse_up(start, MouseButton::Left, Modifiers::default());

    press("space", cx);
    let shown = play_for(&review, Duration::from_secs(1), cx);
    assert_eq!(shown, [Some(steps[0]), Some(steps[1])]);
    let now = top(cx);
    assert!(
        near(now, before),
        "{before:?} to {now:?}, {}",
        moment(&review, cx)
    );
}
