//! Reviewing a recording, through the real screens and real files.

use std::{
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::Duration,
};

use demonstral_engine::{
    Action, Bounds, Button, Drag, FocusedControl, Image, Interaction, Label, LabelSource, Mapping,
    NoImage, Point, Scope, ScreenPoint, Screenshot, SecureFieldCheck, SessionAction, SessionState,
    Shot, Target, WindowContext,
};
use demonstral_exporter::{Format, Preview};
use demonstral_model::{Decision, Parameter, ParameterType, Step, Workflow};
use demonstral_storage::{Recording, SessionStore};
use gpui::{Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext, size};

use super::{
    tests::{click, press, start, start_on},
    *,
};
use crate::system::fake::FakeMac;

mod accessibility;
mod annotations;
mod timeline;

/// The size of the recorded window, in points.
const WINDOW: (f64, f64) = (400., 300.);
const BUTTON: Bounds = Bounds {
    x: 40.,
    y: 90.,
    width: 80.,
    height: 30.,
};

pub(super) struct Fixture {
    pub(super) root: tempfile::TempDir,
    store: SessionStore,
    id: SessionId,
}

impl Fixture {
    /// A finished recording made by `record`.
    pub(super) fn new(record: impl FnOnce(&mut Recording)) -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = store.create("Book a slot", "").unwrap();
        store.transition(id, SessionAction::MakeReady).unwrap();
        let mut recording = store.start_recording(id).unwrap();
        record(&mut recording);
        recording.finish(60_000).unwrap();
        Self { root, store, id }
    }

    /// Three clicks. Only the first has images.
    fn three_clicks() -> Self {
        Self::new(|recording| {
            click_button(recording, 1000, ScreenPoint { x: 0., y: 0. }, 1.);
            for at_ms in [2000, 3000] {
                let none = Image::Unavailable(NoImage::NotInTime);
                record_click(recording, at_ms, button(), none, none);
            }
        })
    }

    fn workflow(&self) -> Workflow {
        self.store.open(self.id).unwrap().workflow
    }

    fn step(&self, index: usize) -> Step {
        self.workflow().steps()[index].clone()
    }

    fn decisions(&self) -> Vec<Decision> {
        let workflow = self.workflow();
        workflow.steps().iter().map(Step::decision).collect()
    }

    fn dir(&self) -> PathBuf {
        self.root.path().join(self.id.to_string())
    }

    fn journal(&self) -> Vec<u8> {
        fs::read(self.dir().join("journal.jsonl")).unwrap()
    }

    /// Starts the app and opens the recording.
    pub(super) fn open<'a>(
        &self,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        self.open_on(Arc::default(), cx)
    }

    fn open_on<'a>(
        &self,
        mac: Arc<FakeMac>,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        let (workspace, cx) = start_on(mac, self.root.path(), cx);
        // Tall enough for every field to be on screen.
        cx.simulate_resize(size(px(1280.), px(2200.)));
        click("open-0", cx);
        (workspace, cx)
    }
}

fn button() -> Target {
    Target::Accessibility {
        role: "AXButton".into(),
        label: Some(Label {
            text: "Approve".into(),
            source: Some(LabelSource::Title),
        }),
        bounds: Some(BUTTON),
    }
}

pub(super) fn record_click(
    recording: &mut Recording,
    at_ms: u64,
    target: Target,
    before: Image,
    after: Image,
) {
    let click = Interaction {
        window: WindowContext {
            app: Some("Fixture".into()),
            title: Some("Fixture Controls".into()),
            number: 1,
        },
        target,
        before,
        after,
    };
    let evidence = [before, after]
        .iter()
        .filter_map(|image| Some(image.screenshot()?.asset))
        .collect();
    recording
        .append(at_ms, Action::Click(Box::new(click)), evidence)
        .unwrap();
}

fn screenshot(
    recording: &mut Recording,
    at_ms: u64,
    origin: ScreenPoint,
    scale: f64,
    shows: u8,
) -> Screenshot {
    let (width, height) = ((WINDOW.0 * scale) as u32, (WINDOW.1 * scale) as u32);
    let shot = Shot {
        scope: Scope::Window(1),
        width,
        height,
        mapping: Mapping { origin, scale },
        window: origin,
        pixels: [shows, 200, 220, 255].repeat((width * height) as usize),
    };
    Screenshot {
        asset: recording.save_shot(&shot).unwrap(),
        scope: shot.scope,
        taken_from_ms: at_ms,
        taken_until_ms: at_ms,
        width,
        height,
        mapping: shot.mapping,
        window: Some(shot.window),
    }
}

/// A click on the button with an image from before and after.
fn click_button(recording: &mut Recording, at_ms: u64, origin: ScreenPoint, scale: f64) {
    let before = screenshot(recording, at_ms - 100, origin, scale, 100);
    let after = screenshot(recording, at_ms + 500, origin, scale, 150);
    let (before, after) = (Image::Captured(before), Image::DidNotSettle(after));
    record_click(recording, at_ms, button(), before, after);
}

pub(super) fn wait_for_save(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

pub(super) fn write(field: &'static str, text: &str, cx: &mut VisualTestContext) {
    click(field, cx);
    press("cmd-a", cx);
    cx.simulate_input(text);
}

pub(super) fn is_shown(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

#[gpui::test]
fn the_panes_are_steps_then_evidence_then_details(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (_, cx) = fixture.open(cx);
    let [steps, evidence, details] =
        ["pane-steps", "pane-evidence", "pane-details"].map(|pane| cx.debug_bounds(pane).unwrap());
    assert!(steps.right() < evidence.left() && evidence.right() < details.left());
    assert!(is_shown("warning", cx) && is_shown("undecided", cx));

    // Everything a decision is about is on screen with it. The stand-in font is wider than the real
    // one and wraps more next to the redaction buttons, so this takes more than the 800 points the
    // window opens with.
    cx.simulate_resize(size(px(1280.), px(1050.)));
    cx.run_until_parked();
    let window = px(1050.);
    for selector in [
        "image-before",
        "image-after",
        "facts",
        "field-instruction",
        "mark-reviewed",
    ] {
        let bounds = cx.debug_bounds(selector).unwrap();
        assert!(bounds.bottom() < window, "{selector}: {bounds:?}");
    }

    // Too small for that, so they are stacked, and nothing is lost.
    cx.simulate_resize(size(px(560.), px(3000.)));
    cx.run_until_parked();
    assert!(!is_shown("pane-steps", cx));
    let mut last = px(0.);
    for selector in ["steps", "image-before", "field-title", "mark-reviewed"] {
        let top = cx.debug_bounds(selector).unwrap().top();
        assert!(top > last, "{selector}");
        last = top;
    }
}

#[gpui::test]
fn selecting_a_step_shows_its_own_evidence(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (_, cx) = fixture.open(cx);
    assert!(is_shown("image-before", cx) && is_shown("image-after", cx));
    assert!(is_shown("highlight", cx));

    click("step-1", cx);
    assert!(!is_shown("image-before", cx) && !is_shown("highlight", cx));
    assert!(is_shown("no-image-before", cx) && is_shown("no-image-after", cx));

    // From the keyboard, which stops at either end.
    press("up", cx);
    assert!(is_shown("image-before", cx));
    press("up", cx);
    assert!(is_shown("image-before", cx));
    press("end", cx);
    press("down", cx);
    assert!(is_shown("no-image-before", cx));
    press("home", cx);
    assert!(is_shown("image-before", cx));
}

#[gpui::test]
fn the_highlight_is_on_the_clicked_control_on_every_kind_of_display(cx: &mut TestAppContext) {
    let near = |a: Pixels, b: Pixels| (a - b).abs() < px(1.);
    for scale in [1., 2.] {
        for (x, y) in [(0., 0.), (-1920., 130.), (200., -1080.5)] {
            let origin = ScreenPoint { x, y };
            let fixture = Fixture::new(|recording| {
                click_button(recording, 1000, origin, scale);
                let after = screenshot(recording, 2500, origin, scale, 90);
                let unknown = Target::Fallback {
                    at: Point { x: 100., y: 60. },
                    secure_field_check: SecureFieldCheck::Unavailable,
                };
                let none = Image::Unavailable(NoImage::NotInTime);
                record_click(recording, 2000, unknown, none, Image::Captured(after));
            });
            let mut cx = cx.new_app();
            let (_, cx) = fixture.open(&mut cx);
            for is_large in [false, true] {
                if is_large {
                    click("image-size", cx);
                }
                let image = cx.debug_bounds("image-before").unwrap();
                let shown = image.size.width / px(WINDOW.0 as f32);
                assert!(shown > 0.5, "the image is large enough to tell");
                assert!(near(image.size.height, px(WINDOW.1 as f32) * shown));
                let highlight = cx.debug_bounds("highlight").unwrap();
                let place = |value: f64| px(value as f32) * shown;
                assert!(near(highlight.left() - image.left(), place(BUTTON.x)));
                assert!(near(highlight.top() - image.top(), place(BUTTON.y)));
                assert!(near(highlight.size.width, place(BUTTON.width)));
                assert!(near(highlight.size.height, place(BUTTON.height)));
            }

            // Without a known control, the point; and on the only image there is.
            click("step-1", cx);
            let image = cx.debug_bounds("image-after").unwrap();
            let shown = image.size.width / px(WINDOW.0 as f32);
            let highlight = cx.debug_bounds("highlight").unwrap();
            assert!(near(highlight.left() - image.left(), px(100.) * shown));
            assert!(near(highlight.top() - image.top(), px(60.) * shown));
        }
    }
}

#[gpui::test]
fn a_drag_is_drawn_where_it_was_on_every_kind_of_display(cx: &mut TestAppContext) {
    let near = |a: Pixels, b: Pixels| (a - b).abs() < px(1.);
    for (origin, scale) in [((-1920., 130.), 1.), ((200., -1080.5), 2.)] {
        let origin = ScreenPoint {
            x: origin.0,
            y: origin.1,
        };
        let path = [(80., 60.), (150., 20.), (200., 90.)].map(|(x, y)| Point { x, y });
        let fixture = Fixture::new(|recording| {
            let before = screenshot(recording, 900, origin, scale, 40);
            let drag = Drag {
                on: Interaction {
                    window: WindowContext {
                        app: Some("Fixture".into()),
                        title: None,
                        number: 1,
                    },
                    target: button(),
                    before: Image::Captured(before),
                    after: Image::Unavailable(NoImage::Stopped),
                },
                button: Button::Main,
                end_ms: 1400,
                path: path.into(),
                cut_short: None,
            };
            let action = Action::Drag(Box::new(drag));
            recording.append(1000, action, vec![before.asset]).unwrap();
        });
        let mut cx = cx.new_app();
        let (_, cx) = fixture.open(&mut cx);
        let image = cx.debug_bounds("image-before").unwrap();
        let shown = image.size.width / px(WINDOW.0 as f32);
        for (selector, at) in [("drag-start", path[0]), ("drag-end", path[2])] {
            let drawn = cx.debug_bounds(selector).unwrap();
            assert!(near(drawn.left() - image.left(), px(at.x as f32) * shown));
            assert!(near(drawn.top() - image.top(), px(at.y as f32) * shown));
        }
        assert!(is_shown("highlight", cx));
    }
}

#[gpui::test]
fn everything_written_survives_a_restart_and_the_events_stay_the_same(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let journal = fixture.journal();
    let (_, window) = fixture.open(cx);
    write("field-goal", "A slot is booked", window);
    write("field-title", "Approve", window);
    write("field-instruction", "Press Approve", window);
    write("field-rationale", "It is due", window);
    write("field-expected", "It is approved", window);
    write("field-observed", "A tick appeared", window);
    click("gate", window);
    write("field-gate-name", "Price", window);
    write("field-gate-instruction", "Ask the account holder", window);
    // Leaving saves without waiting for the delay.
    click("back", window);

    let workflow = fixture.workflow();
    assert_eq!(workflow.goal.as_deref(), Some("A slot is booked"));
    let step = workflow.steps()[0].authored();
    assert_eq!(step.title.as_deref(), Some("Approve"));
    assert_eq!(step.instruction, "Press Approve");
    assert_eq!(step.rationale.as_deref(), Some("It is due"));
    assert_eq!(step.expected_outcome.as_deref(), Some("It is approved"));
    assert_eq!(step.observed_outcome.as_deref(), Some("A tick appeared"));
    let gate = step.approval_gate.as_ref().unwrap();
    assert_eq!(gate.name, "Price");
    assert_eq!(gate.instruction, "Ask the account holder");
    assert_eq!(fixture.journal(), journal);

    // The fields show it again, so adding to one keeps the rest.
    let mut restarted = cx.new_app();
    let (_, window) = fixture.open(&mut restarted);
    click("field-title", window);
    press("down", window);
    window.simulate_input(" it");
    click("gate", window);
    assert!(!is_shown("field-gate-name", window));
    wait_for_save(window);
    let step = fixture.step(0);
    assert_eq!(step.authored().title.as_deref(), Some("Approve it"));
    assert_eq!(step.authored().instruction, "Press Approve");
    assert_eq!(step.authored().approval_gate, None);
    assert_eq!(fixture.journal(), journal);
}

#[gpui::test]
fn each_step_is_decided_and_any_edit_reopens_it(cx: &mut TestAppContext) {
    use Decision::{Excluded, NeedsReview, Reviewed};
    let fixture = Fixture::three_clicks();
    let (_, cx) = fixture.open(cx);
    assert_eq!(fixture.decisions(), [NeedsReview; 3]);

    click("mark-reviewed", cx);
    wait_for_save(cx);
    assert_eq!(fixture.decisions(), [Reviewed, NeedsReview, NeedsReview]);
    write("field-title", "Approve", cx);
    wait_for_save(cx);
    assert_eq!(fixture.decisions(), [NeedsReview; 3]);

    // An unfinished gate cannot be reviewed.
    click("gate", cx);
    assert!(!is_shown("mark-reviewed", cx));
    write("field-gate-name", "Price", cx);
    assert!(!is_shown("mark-reviewed", cx));
    write("field-gate-instruction", "Ask first", cx);
    click("mark-reviewed", cx);

    click("next-undecided", cx);
    click("exclude", cx);
    assert!(!is_shown("mark-reviewed", cx));
    click("next-undecided", cx);
    click("mark-reviewed", cx);
    assert!(!is_shown("next-undecided", cx), "nothing is left");
    wait_for_save(cx);
    assert_eq!(fixture.decisions(), [Reviewed, Excluded, Reviewed]);

    click("step-1", cx);
    click("include", cx);
    click("step-2", cx);
    click("undo-review", cx);
    wait_for_save(cx);
    assert_eq!(fixture.decisions(), [Reviewed, NeedsReview, NeedsReview]);
}

#[gpui::test]
fn editing_an_exported_recording_returns_it_to_review(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let store = &fixture.store;
    store.transition(fixture.id, SessionAction::Export).unwrap();
    let (workspace, cx) = fixture.open(cx);
    let state = |cx: &VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let Screen::Session(view) = &workspace.screen else {
                panic!("not opened");
            };
            let review = view.read(cx).review().unwrap().read(cx);
            review.session().summary.state
        })
    };
    assert_eq!(state(cx), SessionState::Completed);
    write("field-goal", "A slot is booked", cx);
    wait_for_save(cx);
    assert_eq!(state(cx), SessionState::Review);
    let saved = store.open(fixture.id).unwrap().summary.state;
    assert_eq!(saved, SessionState::Review);
}

#[gpui::test]
fn quitting_saves_what_was_just_typed(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let mut cx = cx.new_app();
    let (_, window) = fixture.open(&mut cx);
    write("field-title", "Approve", window);
    assert_eq!(fixture.step(0).authored().title, None);
    cx.quit();
    let title = fixture.step(0).authored().title.clone();
    assert_eq!(title.as_deref(), Some("Approve"));
}

#[gpui::test]
fn quitting_waits_for_a_save_under_way(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let mut cx = cx.new_app();
    let (workspace, window) = fixture.open(&mut cx);
    write("field-title", "Approve", window);
    let saver = workspace.read_with(window, |workspace, cx| {
        let Screen::Session(view) = &workspace.screen else {
            panic!("not opened");
        };
        view.read(cx).review().unwrap().read(cx).saver().clone()
    });

    // Saving reads the old file first. A pipe holds it up there until something is written.
    let path = fixture.dir().join("workflow.json");
    let old = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let saving = thread::spawn({
        let saver = saver.clone();
        move || saver.save()
    });
    while saver.is_waiting() {
        thread::yield_now();
    }
    let releasing = thread::spawn({
        let path = path.clone();
        move || {
            thread::sleep(Duration::from_millis(200));
            fs::write(path, old).unwrap();
        }
    });

    cx.quit();
    let is_saved = fs::symlink_metadata(&path).unwrap().is_file();
    releasing.join().unwrap();
    saving.join().unwrap().unwrap();
    assert!(is_saved, "quit before the save was done");
    let title = fixture.step(0).authored().title.clone();
    assert_eq!(title.as_deref(), Some("Approve"));
}

#[gpui::test]
fn closing_the_window_saves_what_was_just_typed(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (_, cx) = fixture.open(cx);
    write("field-title", "Approve", cx);
    assert_eq!(fixture.step(0).authored().title, None);
    // On a Mac the window is gone before the app quits, so it has to be saved by now.
    assert!(cx.simulate_close());
    let title = fixture.step(0).authored().title.clone();
    assert_eq!(title.as_deref(), Some("Approve"));
}

#[gpui::test]
fn the_selected_step_says_so_wherever_the_focus_is(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (_, cx) = fixture.open(cx);
    for (index, step) in ["step-0", "step-1", "step-2"].into_iter().enumerate() {
        click(step, cx);
        for focus in [step, "field-title"] {
            click(focus, cx);
            let row = cx.debug_bounds(step).unwrap();
            let label = cx.debug_bounds("selected-label").unwrap();
            assert!(
                row.contains(&label.origin),
                "step {index}, focus in {focus}"
            );
            assert!(row.contains(&label.bottom_right()), "step {index}");
        }
    }
}

#[gpui::test]
fn a_failed_save_is_shown_and_never_loses_edits_silently(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let set_mode = |mode| fs::set_permissions(fixture.dir(), Permissions::from_mode(mode)).unwrap();
    let (workspace, cx) = fixture.open(cx);
    let is_open = |cx: &VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            matches!(workspace.screen, Screen::Session(_))
        })
    };
    set_mode(0o500);
    write("field-title", "Approve", cx);
    wait_for_save(cx);
    assert!(is_shown("save-again", cx));

    click("back", cx);
    assert_eq!(cx.pending_prompt().unwrap().0, "Leave without saving?");
    cx.simulate_prompt_answer("Stay");
    cx.run_until_parked();
    assert!(is_open(cx));

    set_mode(0o700);
    click("save-again", cx);
    assert!(!is_shown("save-again", cx));
    let title = fixture.step(0).authored().title.clone();
    assert_eq!(title.as_deref(), Some("Approve"));

    set_mode(0o500);
    write("field-title", "Never mind", cx);
    press("cmd-n", cx);
    cx.simulate_prompt_answer("Leave without saving");
    cx.run_until_parked();
    set_mode(0o700);
    assert!(!is_open(cx));
}

#[gpui::test]
fn a_missing_image_file_is_explained_and_can_be_decided(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    fs::remove_file(fixture.dir().join("assets/asset-001.png")).unwrap();
    let (_, cx) = fixture.open(cx);
    assert!(is_shown("no-image-before", cx) && is_shown("image-after", cx));
    assert!(is_shown("mark-reviewed", cx));
    let folded = cx.debug_bounds("pane-steps").unwrap().top();
    click("explain", cx);
    assert!(cx.debug_bounds("pane-steps").unwrap().top() > folded);
}

#[gpui::test]
fn a_recording_without_steps_says_what_to_do(cx: &mut TestAppContext) {
    let fixture = Fixture::new(|_| {});
    let (workspace, cx) = fixture.open(cx);
    assert!(is_shown("empty", cx) && !is_shown("mark-reviewed", cx));
    write("field-goal", "A slot is booked", cx);
    press("cmd-n", cx);
    assert!(workspace.read_with(cx, |workspace, _| matches!(
        workspace.screen,
        Screen::New(_)
    )));
    let goal = fixture.workflow().goal;
    assert_eq!(goal.as_deref(), Some("A slot is booked"));
}

#[gpui::test]
fn long_text_is_shown_in_full(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (_, cx) = fixture.open(cx);
    let height =
        |cx: &mut VisualTestContext| cx.debug_bounds("field-rationale").unwrap().size.height;
    let one_row = height(cx);
    let text = "The slot has to be approved before noon. ".repeat(8);
    write("field-rationale", text.trim(), cx);
    assert!(height(cx) > one_row * 2.);
    // Up from the end and typing there changes the text in the middle.
    press("up", cx);
    cx.simulate_input("X");
    wait_for_save(cx);
    let rationale = fixture.step(0).authored().rationale.clone().unwrap();
    assert_eq!(rationale.replace('X', ""), text.trim());
    let at = rationale.find('X').unwrap();
    assert!(at > 0 && at < text.trim().len(), "{at}");
}

/// Two clicks that share the image from before the second, and one without images.
fn sharing_clicks() -> Fixture {
    Fixture::new(|recording| {
        let origin = ScreenPoint { x: 0., y: 0. };
        let [first, shared, last] = [(900, 10), (1500, 20), (2500, 30)]
            .map(|(at_ms, shows)| screenshot(recording, at_ms, origin, 1., shows));
        let [first, shared, last] = [first, shared, last].map(Image::Captured);
        record_click(recording, 1000, button(), first, shared);
        record_click(recording, 2000, button(), shared, last);
        let none = Image::Unavailable(NoImage::NotInTime);
        record_click(recording, 3000, button(), none, none);
    })
}

fn assets(fixture: &Fixture) -> Vec<String> {
    let files = fs::read_dir(fixture.dir().join("assets")).unwrap();
    let mut names: Vec<_> = files
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[gpui::test]
fn deleting_a_step_asks_first_and_then_removes_its_evidence(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let before = fixture.journal();
    let (_, window) = fixture.open(cx);
    click("delete-step", window);
    let (title, detail) = window.pending_prompt().unwrap();
    assert_eq!(title, "Delete step-001?");
    for part in [
        "cannot be undone",
        "Demonstral's storage",
        "backups",
        "forensics",
    ] {
        assert!(detail.contains(part), "{part}");
    }
    window.simulate_prompt_answer("Cancel");
    wait_for_save(window);
    assert_eq!(fixture.workflow().steps().len(), 3);
    assert_eq!(fixture.journal(), before);

    // What was typed just before is not lost.
    write("field-goal", "A slot is booked", window);
    click("delete-step", window);
    window.simulate_prompt_answer("Delete step");
    window.run_until_parked();
    assert_eq!(assets(&fixture), ["asset-002.png", "asset-003.png"]);
    assert!(
        !String::from_utf8(fixture.journal())
            .unwrap()
            .contains("event-001")
    );
    // The next step is selected, with the shared image.
    assert!(is_shown("image-before", window) && is_shown("image-after", window));
    assert!(!is_shown("step-2", window) && !is_shown("save-again", window));
    // The keyboard goes on in the list.
    press("down", window);
    assert!(is_shown("no-image-before", window));

    let mut restarted = cx.new_app();
    let (_, window) = fixture.open(&mut restarted);
    assert!(is_shown("image-before", window) && !is_shown("step-2", window));
    let workflow = fixture.workflow();
    let ids: Vec<_> = workflow.steps().iter().map(|step| step.id.0).collect();
    assert_eq!(ids, [2, 3]);
    assert_eq!(workflow.goal.as_deref(), Some("A slot is booked"));
}

#[gpui::test]
fn deleting_every_step_leaves_an_empty_recording(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, window) = fixture.open(cx);
    for _ in 0..3 {
        click("delete-step", window);
        window.simulate_prompt_answer("Delete step");
        window.run_until_parked();
    }
    assert!(is_shown("empty", window));
    assert!(assets(&fixture).is_empty());
    let mut restarted = cx.new_app();
    let (_, window) = fixture.open(&mut restarted);
    assert!(is_shown("empty", window));
}

#[gpui::test]
fn a_deletion_that_fails_is_reported_and_can_be_tried_again(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let folder = fixture.dir().join("assets");
    let set_mode = |mode| fs::set_permissions(&folder, Permissions::from_mode(mode)).unwrap();
    let (_, cx) = fixture.open(cx);
    set_mode(0o500);
    click("delete-step", cx);
    cx.simulate_prompt_answer("Delete step");
    cx.run_until_parked();
    assert!(is_shown("save-again", cx));
    // A later edit does not hide that the images are still there.
    write("field-title", "Approve", cx);
    wait_for_save(cx);
    assert!(is_shown("save-again", cx));
    click("back", cx);
    assert!(cx.pending_prompt().unwrap().1.contains("may still be in"));
    cx.simulate_prompt_answer("Stay");
    cx.run_until_parked();

    set_mode(0o700);
    click("save-again", cx);
    assert!(!is_shown("save-again", cx));
    assert_eq!(assets(&fixture), ["asset-002.png", "asset-003.png"]);
    let title = fixture.step(0).authored().title.clone();
    assert_eq!(title.as_deref(), Some("Approve"));
}

#[gpui::test]
fn the_library_finishes_a_deletion_that_was_cut_short(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let mut session = fixture.store.open(fixture.id).unwrap();
    let first = session.workflow.steps()[0].id;
    let removal = session.delete_step(first);
    let folder = fixture.dir().join("assets");
    let set_mode = |mode| fs::set_permissions(&folder, Permissions::from_mode(mode)).unwrap();
    set_mode(0o500);
    let store = &fixture.store;
    let deleted = store.remove(fixture.id, &session.workflow, removal);
    assert!(deleted.is_err());
    set_mode(0o700);
    assert_eq!(assets(&fixture).len(), 3);

    let (_, cx) = start(fixture.root.path(), cx);
    cx.run_until_parked();
    assert_eq!(assets(&fixture), ["asset-002.png", "asset-003.png"]);
}

/// Drags from one place to another. Both are fractions of the size of `on`.
pub(super) fn drag(on: &'static str, from: (f32, f32), to: (f32, f32), cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds(on).unwrap();
    let place = |(x, y): (f32, f32)| {
        bounds.origin + gpui::point(bounds.size.width * x, bounds.size.height * y)
    };
    let (none, left) = (Modifiers::default(), MouseButton::Left);
    cx.simulate_mouse_down(place(from), left, none);
    cx.simulate_mouse_move(place(to), left, none);
    cx.simulate_mouse_up(place(to), left, none);
    cx.run_until_parked();
}

/// Where an area is on the image, as fractions of its size: left, top, width and height.
fn area(selector: &'static str, cx: &mut VisualTestContext) -> [f32; 4] {
    let image = cx.debug_bounds("image-before").unwrap();
    let area = cx.debug_bounds(selector).unwrap();
    [
        (area.left() - image.left()) / image.size.width,
        (area.top() - image.top()) / image.size.height,
        area.size.width / image.size.width,
        area.size.height / image.size.height,
    ]
}

fn assert_near(actual: [f32; 4], expected: [f32; 4]) {
    let is_near = actual
        .iter()
        .zip(expected)
        .all(|(a, b)| (a - b).abs() < 0.01);
    assert!(is_near, "{actual:?} is not {expected:?}");
}

/// Every file of the recording, one after the other.
fn everything_stored(fixture: &Fixture) -> Vec<u8> {
    let mut stored = Vec::new();
    for name in ["session.json", "workflow.json", "journal.jsonl"] {
        stored.extend(fs::read(fixture.dir().join(name)).unwrap());
    }
    for name in assets(fixture) {
        stored.extend(fs::read(fixture.dir().join("assets").join(name)).unwrap());
    }
    stored
}

#[gpui::test]
fn areas_can_be_changed_or_cancelled_without_touching_the_stored_image(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let before = everything_stored(&fixture);
    let (_, cx) = fixture.open(cx);
    click("redact-before", cx);
    assert!(!is_shown("image-after", cx) && !is_shown("apply-redaction", cx));
    // Too small to be meant.
    drag("image-before", (0.5, 0.5), (0.501, 0.501), cx);
    assert!(!is_shown("area-0", cx));

    drag("image-before", (0.2, 0.2), (0.4, 0.5), cx);
    assert_near(area("area-0", cx), [0.2, 0.2, 0.2, 0.3]);
    // Moved by half its size, then resized at two corners, the second time past the other side.
    drag("area-0", (0.5, 0.5), (1., 1.), cx);
    assert_near(area("area-0", cx), [0.3, 0.35, 0.2, 0.3]);
    let place = cx.debug_bounds("area-0").unwrap();
    drag("area-0-bottom-right", (0.5, 0.5), (0.5, 0.5), cx);
    assert_eq!(cx.debug_bounds("area-0").unwrap(), place);
    drag("area-0-top-left", (0.5, 0.5), (-1.5, 0.5), cx);
    let [left, _, width, _] = area("area-0", cx);
    assert!(left < 0.3 && (left + width - 0.5).abs() < 0.01);
    // Never beyond the image.
    drag("area-0", (0.5, 0.5), (30., 30.), cx);
    let [left, top, width, height] = area("area-0", cx);
    assert!((left + width - 1.).abs() < 0.01 && (top + height - 1.).abs() < 0.01);

    drag("image-before", (0.1, 0.1), (0.2, 0.2), cx);
    assert!(is_shown("area-1", cx));
    click("remove-area", cx);
    assert!(is_shown("area-0", cx) && !is_shown("area-1", cx));

    // Neither reviewed nor left behind while it could seem to be applied.
    assert!(!is_shown("mark-reviewed", cx));
    click("step-2", cx);
    assert!(is_shown("area-0", cx));
    click("cancel-redaction", cx);
    assert!(!is_shown("area-0", cx) && is_shown("image-after", cx));
    assert!(is_shown("mark-reviewed", cx));
    wait_for_save(cx);
    assert_eq!(everything_stored(&fixture), before);
}

#[gpui::test]
fn areas_can_be_marked_with_the_keyboard(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (workspace, cx) = fixture.open(cx);
    click("redact-before", cx);
    click("add-area", cx);
    let [left, top, width, height] = area("area-0", cx);
    // Four points each, of a window of 400 by 300.
    let (x, y) = (4. / WINDOW.0 as f32, 4. / WINDOW.1 as f32);
    for _ in 0..5 {
        press("left", cx);
        press("down", cx);
        press("shift-right", cx);
        press("shift-up", cx);
    }
    let expected = [left - 5. * x, top + 5. * y, width + 5. * x, height - 5. * y];
    assert_near(area("area-0", cx), expected);
    press("delete", cx);
    assert!(!is_shown("area-0", cx) && is_shown("add-area", cx));
    // Where the next one is added.
    press("enter", cx);
    assert!(is_shown("area-0", cx));
    // Cancels, instead of going back to the library.
    press("escape", cx);
    assert!(!is_shown("add-area", cx));
    let is_open = |workspace: &Workspace| matches!(workspace.screen, Screen::Session(_));
    assert!(workspace.read_with(cx, |workspace, _| is_open(workspace)));
}

#[gpui::test]
fn applying_a_redaction_asks_first_and_then_replaces_the_image_everywhere(cx: &mut TestAppContext) {
    use Decision::{NeedsReview, Reviewed};
    let fixture = sharing_clicks();
    let (_, window) = fixture.open(cx);
    for _ in 0..3 {
        click("mark-reviewed", window);
        if is_shown("next-undecided", window) {
            click("next-undecided", window);
        }
    }
    wait_for_save(window);
    assert_eq!(fixture.decisions(), [Reviewed; 3]);

    // The image from after the first click is also the one from before the second.
    click("step-0", window);
    click("redact-after", window);
    drag("image-after", (0.25, 0.25), (0.75, 0.5), window);
    click("apply-redaction", window);
    let (title, detail) = window.pending_prompt().unwrap();
    assert!(title.contains("permanently"));
    for part in ["cannot be undone", "original image is deleted", "backups"] {
        assert!(detail.contains(part), "{part}");
    }
    window.simulate_prompt_answer("Cancel");
    window.run_until_parked();
    assert_eq!(assets(&fixture).len(), 3);
    assert!(is_shown("area-0", window));

    click("apply-redaction", window);
    window.simulate_prompt_answer("Apply redaction");
    window.run_until_parked();
    assert!(is_shown("image-after", window) && !is_shown("area-0", window));
    let left = ["asset-001.png", "asset-003.png", "asset-004.png"];
    assert_eq!(assets(&fixture), left);
    assert_eq!(fixture.decisions(), [NeedsReview, NeedsReview, Reviewed]);
    let redacted = image::open(fixture.dir().join("assets/asset-004.png")).unwrap();
    let redacted = redacted.into_rgba8();
    for (x, y, pixel) in redacted.enumerate_pixels() {
        let is_inside = (101..299).contains(&x) && (76..149).contains(&y);
        let is_outside = !(99..301).contains(&x) || !(74..151).contains(&y);
        if is_inside {
            assert_eq!(pixel.0, [0, 0, 0, 255], "{x}, {y}");
        } else if is_outside {
            assert_eq!(pixel.0, [20, 200, 220, 255], "{x}, {y}");
        }
    }
    click("step-1", window);
    assert!(is_shown("image-before", window) && is_shown("mark-reviewed", window));

    let mut restarted = cx.new_app();
    let (_, window) = fixture.open(&mut restarted);
    assert!(is_shown("image-before", window) && is_shown("image-after", window));
    assert_eq!(assets(&fixture), left);
}

#[gpui::test]
fn a_captured_text_is_replaced_or_removed_everywhere(cx: &mut TestAppContext) {
    use Decision::{NeedsReview, Reviewed};
    let fixture = sharing_clicks();
    let has = |text: &str| {
        let stored = everything_stored(&fixture);
        stored
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    };
    let (_, window) = fixture.open(cx);
    write("field-goal", "Approve it", window);
    write("field-title", "Approve", window);
    click("add-branch-note", window);
    window.simulate_input("Approve is grey");
    write("field-branch-then-0", "Wait", window);
    click("toggle-details", window);
    write("field-trigger", "Approve is due", window);
    click("toggle-details", window);
    click("mark-reviewed", window);
    wait_for_save(window);
    assert_eq!(fixture.decisions()[0], Reviewed);
    assert!(has("Approve"));

    click("redact-text-label", window);
    window.simulate_input("Approve now");
    assert!(!is_shown("apply-text", window), "it still has the original");
    press("cmd-a", window);
    window.simulate_input("Submit");
    click("apply-text", window);
    let (_, detail) = window.pending_prompt().unwrap();
    assert!(detail.contains("cannot be undone") && detail.contains("Images can still show"));
    window.simulate_prompt_answer("Cancel");
    window.run_until_parked();
    assert!(has("Approve"));
    click("apply-text", window);
    window.simulate_prompt_answer("Replace text");
    window.run_until_parked();
    assert!(!has("Approve") && !is_shown("field-replacement", window));
    assert_eq!(fixture.decisions(), [NeedsReview; 3]);

    // The fields do not bring the original back.
    click("field-goal", window);
    window.simulate_input("!");
    click("field-branch-then-0", window);
    window.simulate_input("!");
    click("toggle-details", window);
    click("field-trigger", window);
    window.simulate_input("!");
    click("toggle-details", window);
    wait_for_save(window);
    assert!(!has("Approve"));
    let workflow = fixture.workflow();
    assert_eq!(workflow.goal.as_deref(), Some("Submit it!"));
    let step = workflow.steps()[0].authored();
    assert_eq!(step.title.as_deref(), Some("Submit"));
    assert_eq!(step.branch_notes[0].condition, "Submit is grey");
    let trigger = workflow.details().trigger.as_deref();
    assert_eq!(trigger, Some("Submit is due!"));
    assert_eq!(step.instruction, "Click “Submit” (button)");

    // Without a replacement it is removed, and then there is nothing left to redact.
    click("redact-text-window", window);
    click("apply-text", window);
    window.simulate_prompt_answer("Remove text");
    window.run_until_parked();
    assert!(!has("Fixture Controls") && !is_shown("redact-text-window", window));
    click("redact-text-app", window);
    press("escape", window);
    assert!(!is_shown("field-replacement", window) && has("Fixture"));
}

#[gpui::test]
fn a_redaction_that_fails_is_reported_and_can_be_tried_again(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let folder = fixture.dir().join("assets");
    let set_mode = |mode| fs::set_permissions(&folder, Permissions::from_mode(mode)).unwrap();
    let (workspace, cx) = fixture.open(cx);
    click("redact-before", cx);
    click("add-area", cx);

    // Not applied yet, so leaving asks, and does not go on by itself.
    click("back", cx);
    let (title, _) = cx.pending_prompt().unwrap();
    assert_eq!(title, "Leave without applying the redaction?");
    cx.simulate_prompt_answer("Stay");
    cx.run_until_parked();
    assert!(is_shown("area-0", cx));

    set_mode(0o500);
    click("apply-redaction", cx);
    cx.simulate_prompt_answer("Apply redaction");
    cx.run_until_parked();
    assert!(is_shown("save-again", cx) && is_shown("image-before", cx));
    click("back", cx);
    assert!(cx.pending_prompt().unwrap().1.contains("may still be in"));
    cx.simulate_prompt_answer("Stay");
    cx.run_until_parked();
    set_mode(0o700);
    click("save-again", cx);
    assert!(!is_shown("save-again", cx) && is_shown("image-before", cx));
    let left = ["asset-002.png", "asset-003.png", "asset-004.png"];
    assert_eq!(assets(&fixture), left);

    click("redact-before", cx);
    click("add-area", cx);
    click("back", cx);
    cx.simulate_prompt_answer("Leave without applying");
    cx.run_until_parked();
    let is_library = |workspace: &Workspace| matches!(workspace.screen, Screen::Library(_));
    assert!(workspace.read_with(cx, |workspace, _| is_library(workspace)));
    assert_eq!(assets(&fixture), left);
}

#[gpui::test]
fn workflow_details_are_written_one_by_one_and_survive_a_restart(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (_, window) = fixture.open(cx);
    window.simulate_resize(size(px(1280.), px(5000.)));
    assert!(!is_shown("field-trigger", window));
    click("toggle-details", window);
    write("field-trigger", "A customer calls", window);
    write("field-success", "The slot is booked", window);
    for (add, field) in [
        ("add-prerequisite", "field-prerequisite-0"),
        ("add-assumption", "field-assumption-0"),
        ("add-permission", "field-permission-0"),
        ("add-limitation", "field-limitation-0"),
        ("add-check", "field-check-0"),
    ] {
        assert!(!is_shown(field, window), "nothing is filled in");
        click(add, window);
        // It has the focus already.
        window.simulate_input(field);
    }
    for text in ["Who pays?", "", "By when?", "Why?"] {
        click("add-question", window);
        window.simulate_input(text);
    }
    click("remove-question-1", window);
    click("back", window);
    let details = fixture.workflow().details().clone();
    assert_eq!(details.trigger.as_deref(), Some("A customer calls"));
    let success = details.success_criterion.as_deref();
    assert_eq!(success, Some("The slot is booked"));
    assert_eq!(details.prerequisites, ["field-prerequisite-0"]);
    assert_eq!(details.assumptions, ["field-assumption-0"]);
    assert_eq!(details.permissions, ["field-permission-0"]);
    assert_eq!(details.limitations, ["field-limitation-0"]);
    assert_eq!(details.verification, ["field-check-0"]);
    assert_eq!(details.questions, ["By when?", "Why?"]);

    // They are shown again, so changing one keeps the rest.
    let mut restarted = cx.new_app();
    let (_, window) = fixture.open(&mut restarted);
    window.simulate_resize(size(px(1280.), px(5000.)));
    click("toggle-details", window);
    write("field-question-1", "Why not?", window);
    write("field-trigger", " ", window);
    wait_for_save(window);
    let details = fixture.workflow().details().clone();
    assert_eq!(details.questions, ["By when?", "Why not?"]);
    assert_eq!(details.trigger, None);
}

#[gpui::test]
fn a_branch_note_reopens_its_step_and_changes_nothing_recorded(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let journal = fixture.journal();
    let (_, cx) = fixture.open(cx);
    click("mark-reviewed", cx);
    click("add-branch-note", cx);
    wait_for_save(cx);
    assert_eq!(fixture.decisions()[0], Decision::Reviewed, "it is blank");
    cx.simulate_input("No slot is free");
    wait_for_save(cx);
    assert_eq!(fixture.decisions()[0], Decision::NeedsReview);
    assert!(!is_shown("mark-reviewed", cx), "it is half a note");
    write("field-branch-then-0", "Choose another date", cx);
    click("mark-reviewed", cx);
    wait_for_save(cx);
    let step = fixture.step(0);
    assert_eq!(step.decision(), Decision::Reviewed);
    let [note] = &step.authored().branch_notes[..] else {
        panic!("{step:?}");
    };
    assert_eq!(note.condition, "No slot is free");
    assert_eq!(note.outcome, "Choose another date");
    assert!(is_shown("facts", cx));

    // It belongs to this step only.
    click("step-1", cx);
    assert!(!is_shown("field-branch-if-0", cx));
    click("step-0", cx);
    click("remove-branch-note-1", cx);
    wait_for_save(cx);
    let step = fixture.step(0);
    assert!(step.authored().branch_notes.is_empty());
    assert_eq!(step.decision(), Decision::NeedsReview);
    assert_eq!(fixture.journal(), journal);
}

#[gpui::test]
fn the_preview_follows_the_workflow_and_details_need_confirmation(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (_, cx) = fixture.open(cx);
    cx.simulate_resize(size(px(1280.), px(4000.)));
    ready_to_export(&fixture, cx);
    // Once the review is complete, it is always there.
    assert!(is_shown("export-to", cx) && is_shown("guide", cx));
    assert!(!is_shown("toggle-preview", cx));
    // Confirming changes nothing in it, and it takes no text.
    click("confirm", cx);
    click("confirm", cx);
    click("guide", cx);
    cx.simulate_input("mine");
    press("pagedown", cx);
    press("up", cx);
    assert!(is_shown("guide", cx) && is_shown("export-to", cx));

    click("toggle-details", cx);
    click("add-question", cx);
    assert!(is_shown("export-to", cx), "it is blank");
    cx.simulate_input("Who pays?");
    assert_eq!(to_do(cx), ["todo-confirmation"]);
    assert!(!is_shown("guide", cx), "it is out of date");
    wait_for_save(cx);
    assert!(is_shown("guide", cx));
    let preview = Preview::new(&fixture.store, fixture.id, &|| false).unwrap();
    let guide: String = preview
        .guide(Format::Folder)
        .iter()
        .map(|part| &*part.markdown)
        .collect();
    assert!(guide.contains("(human-authored):** Who pays?\n"));

    // What will be exported is on screen, wherever it was hidden before.
    click("toggle-details", cx);
    click("back-to-steps", cx);
    assert!(!is_shown("field-question-0", cx));
    click("open-export", cx);
    assert!(is_shown("field-question-0", cx));
}

#[gpui::test]
fn a_preview_does_not_outlive_what_was_removed(cx: &mut TestAppContext) {
    let redact_label: fn(&mut VisualTestContext) = |cx| {
        click("redact-text-label", cx);
        click("apply-text", cx);
        cx.simulate_prompt_answer("Remove text");
    };
    let redact_image: fn(&mut VisualTestContext) = |cx| {
        click("redact-before", cx);
        click("add-area", cx);
        click("apply-redaction", cx);
        cx.simulate_prompt_answer("Apply redaction");
    };
    let delete_step: fn(&mut VisualTestContext) = |cx| {
        click("delete-step", cx);
        cx.simulate_prompt_answer("Delete step");
    };
    for remove in [redact_label, redact_image, delete_step] {
        let fixture = sharing_clicks();
        let mut cx = cx.new_app();
        let (_, cx) = fixture.open(&mut cx);
        cx.simulate_resize(size(px(1280.), px(4000.)));
        click("open-export", cx);
        click("toggle-preview", cx);
        assert!(is_shown("guide", cx));
        // Going back and forth alone keeps it.
        click("back-to-steps", cx);
        click("open-export", cx);
        assert!(is_shown("guide", cx));
        click("back-to-steps", cx);

        remove(cx);
        cx.run_until_parked();
        click("open-export", cx);
        assert!(!is_shown("guide", cx));
        click("toggle-preview", cx);
        assert!(is_shown("guide", cx));
    }
}

#[gpui::test]
fn a_preview_that_is_loading_is_dropped_by_a_removal(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (workspace, cx) = fixture.open(cx);
    cx.simulate_resize(size(px(1280.), px(4000.)));
    click("delete-step", cx);
    cx.simulate_prompt_answer("Delete step");
    // The deletion is still to be carried out, and the preview starts before that.
    workspace.update(cx, |workspace, cx| {
        let Screen::Session(view) = &workspace.screen else {
            panic!("not opened");
        };
        let review = view.read(cx).review().unwrap().clone();
        review.update(cx, |review, cx| review.toggle_preview(cx));
    });
    cx.run_until_parked();
    assert_eq!(fixture.workflow().steps().len(), 2);
    click("open-export", cx);
    assert!(!is_shown("guide", cx));
}

/// What the export screen says is still to be done.
fn to_do(cx: &mut VisualTestContext) -> Vec<&'static str> {
    let all = [
        "todo-goal",
        "todo-decisions",
        "todo-text-entries",
        "todo-inputs",
        "todo-included",
        "todo-confirmation",
    ];
    all.into_iter().filter(|name| is_shown(name, cx)).collect()
}

fn state(fixture: &Fixture) -> SessionState {
    fixture.store.open(fixture.id).unwrap().summary.state
}

#[gpui::test]
fn export_waits_for_every_part_of_the_review(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (_, cx) = fixture.open(cx);
    cx.simulate_resize(size(px(1280.), px(4000.)));
    click("open-export", cx);
    let all = ["todo-goal", "todo-decisions", "todo-confirmation"];
    assert_eq!(to_do(cx), all);
    assert!(is_shown("export-unavailable", cx) && !is_shown("export-to", cx));
    assert!(is_shown("confirm-later", cx) && !is_shown("confirm", cx));

    // The goal can be written here.
    write("field-goal", "A slot is booked", cx);
    assert_eq!(to_do(cx), all[1..]);
    for _ in 0..3 {
        click("go-to-undecided", cx);
        assert!(!is_shown("export", cx));
        click("exclude", cx);
        click("open-export", cx);
    }
    assert_eq!(to_do(cx), ["todo-included", "todo-confirmation"]);
    assert!(!is_shown("confirm", cx));
    press("escape", cx);
    click("step-0", cx);
    click("include", cx);
    click("mark-reviewed", cx);
    click("open-export", cx);
    assert_eq!(to_do(cx), ["todo-confirmation"]);
    assert!(!is_shown("export-to", cx));
    click("confirm", cx);
    assert!(to_do(cx).is_empty() && is_shown("export-to", cx));
    click("confirm", cx);
    assert!(!is_shown("export-to", cx));
    click("confirm", cx);

    // Any change asks for it again, also a change of a decision.
    write("field-goal", "Two slots are booked", cx);
    assert_eq!(to_do(cx), ["todo-confirmation"]);
    click("confirm", cx);
    click("back-to-steps", cx);
    click("undo-review", cx);
    click("mark-reviewed", cx);
    click("open-export", cx);
    assert_eq!(to_do(cx), ["todo-confirmation"]);
    click("confirm", cx);
    // Unless there is none, it survives a restart.
    wait_for_save(cx);
    assert!(fixture.workflow().remaining().is_empty());
}

/// A field that has the focus.
fn record_text_entry(recording: &mut Recording, at_ms: u64, label: Option<&str>) {
    let field = FocusedControl {
        window: WindowContext {
            app: Some("Fixture".into()),
            title: Some("Fixture Controls".into()),
            number: 1,
        },
        target: Target::Accessibility {
            role: "AXTextField".into(),
            label: label.map(|text| Label {
                text: text.into(),
                source: Some(LabelSource::Description),
            }),
            bounds: Some(BUTTON),
        },
    };
    let action = Action::TextEntry(Box::new(field));
    recording.append(at_ms, action, vec![]).unwrap();
}

#[gpui::test]
fn a_text_entry_is_rewritten_or_excluded_before_export(cx: &mut TestAppContext) {
    let fixture = Fixture::new(|recording| {
        record_text_entry(recording, 1000, Some("Note"));
        record_text_entry(recording, 2000, None);
    });
    let (workspace, cx) = fixture.open(cx);
    let summary = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let Screen::Session(session) = &workspace.screen else {
                panic!("not reviewing");
            };
            let review = session.read(cx).review().unwrap();
            review.read(cx).text_entry_summary()
        })
    };
    let named = summary(cx);
    let note = "step-001: Text entry: needs your input (“Note”)";
    let unlabelled = "step-002: Text entry: needs your input (label unavailable)";
    assert!(
        named.contains(note) && named.contains(unlabelled),
        "{named}"
    );
    assert!(is_shown("warning", cx) && is_shown("no-image-before", cx));

    // It cannot be marked as reviewed as it is.
    assert!(!is_shown("mark-reviewed", cx));
    write("field-goal", "A note is written", cx);
    click("open-export", cx);
    let left = ["todo-decisions", "todo-text-entries", "todo-confirmation"];
    assert_eq!(to_do(cx), left);
    assert!(!is_shown("export-to", cx));
    click("back-to-steps", cx);

    write("field-instruction", "Enter the reason", cx);
    click("mark-reviewed", cx);
    let named = summary(cx);
    assert!(
        !named.contains(note) && named.contains(unlabelled),
        "{named}"
    );
    // Without an instruction it is open again.
    write("field-instruction", " ", cx);
    assert!(!is_shown("mark-reviewed", cx) && summary(cx).contains(note));
    write("field-instruction", "Enter the reason for the visit", cx);
    click("mark-reviewed", cx);

    click("step-1", cx);
    click("exclude", cx);
    assert_eq!(summary(cx), "No text entry needs your input.");
    cx.simulate_resize(size(px(1280.), px(4000.)));
    click("open-export", cx);
    assert_eq!(to_do(cx), ["todo-confirmation"]);
    click("confirm", cx);
    assert!(is_shown("export-to", cx));
    wait_for_save(cx);
    let step = fixture.step(0);
    assert_eq!(
        step.authored().instruction,
        "Enter the reason for the visit"
    );
    assert_eq!(
        fixture.decisions(),
        [Decision::Reviewed, Decision::Excluded]
    );
}

/// Reviews everything and opens the export screen, ready to export.
fn ready_to_export(fixture: &Fixture, cx: &mut VisualTestContext) {
    review_for_export("A slot is booked", fixture.workflow().steps().len(), cx);
}

/// The same for a recording with this many steps.
pub(super) fn review_for_export(goal: &str, steps: usize, cx: &mut VisualTestContext) {
    write("field-goal", goal, cx);
    for _ in 0..steps {
        // Not if it is excluded.
        if is_shown("mark-reviewed", cx) {
            click("mark-reviewed", cx);
        }
        if is_shown("next-undecided", cx) {
            click("next-undecided", cx);
        }
    }
    // Tall enough for a part of the preview with its images.
    cx.simulate_resize(size(px(1280.), px(4000.)));
    click("open-export", cx);
    click("confirm", cx);
}

/// Exports to a path, as if it had been chosen in the save dialog.
pub(super) fn export_to(path: &Path, cx: &mut VisualTestContext) {
    click("export-to", cx);
    cx.simulate_new_path_selection(|_| Some(path.into()));
    cx.run_until_parked();
}

#[gpui::test]
fn a_reviewed_recording_is_exported_and_completed(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    ready_to_export(&fixture, cx);
    let outside = tempfile::tempdir().unwrap();

    click("export-to", cx);
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    assert!(is_shown("export-to", cx) && !is_shown("exported", cx));
    assert!(!is_shown("not-exported", cx), "cancelling is no failure");

    let taken = outside.path().join("taken");
    fs::write(&taken, "mine").unwrap();
    click("export-to", cx);
    // Not twice at the same time.
    assert!(is_shown("export-unavailable", cx));
    cx.simulate_new_path_selection(|_| Some(taken.clone()));
    cx.run_until_parked();
    assert!(is_shown("not-exported", cx));
    assert_eq!(fs::read(&taken).unwrap(), b"mine");
    assert_eq!(state(&fixture), SessionState::Review);

    // Only what the preview shows can be exported.
    let bundle = outside.path().join("bundle");
    write("field-goal", "Two slots are booked", cx);
    click("confirm", cx);
    assert!(is_shown("preview-preparing", cx) && !is_shown("export-to", cx));
    wait_for_save(cx);
    click("export-to", cx);
    cx.simulate_new_path_selection(|_| Some(bundle.clone()));
    cx.run_until_parked();
    assert!(is_shown("exported", cx) && is_shown("export-to", cx));
    let guide = fs::read_to_string(bundle.join("workflow.md")).unwrap();
    assert!(guide.starts_with("# Two slots are booked\n"));
    assert_eq!(fs::read_dir(bundle.join("screenshots")).unwrap().count(), 3);
    assert_eq!(state(&fixture), SessionState::Completed);
    // Saving what was waiting before the export does not undo that.
    wait_for_save(cx);
    assert_eq!(state(&fixture), SessionState::Completed);

    // It can be exported again, until something changes.
    let again = outside.path().join("again");
    click("export-to", cx);
    cx.simulate_new_path_selection(|_| Some(again.clone()));
    cx.run_until_parked();
    assert!(again.join("manifest.json").exists());
    write("field-goal", "Three slots are booked", cx);
    wait_for_save(cx);
    assert!(!is_shown("exported", cx) && !is_shown("export-to", cx));
    assert_eq!(state(&fixture), SessionState::Review);
}

#[gpui::test]
fn export_is_not_offered_without_steps_or_during_a_redaction(cx: &mut TestAppContext) {
    let fixture = Fixture::new(|_| {});
    let mut other = cx.new_app();
    let (_, window) = fixture.open(&mut other);
    assert!(is_shown("empty", window) && !is_shown("open-export", window));

    let fixture = sharing_clicks();
    let (_, window) = fixture.open(cx);
    click("redact-before", window);
    click("add-area", window);
    assert!(!is_shown("open-export", window));
    click("cancel-redaction", window);
    assert!(is_shown("open-export", window));
}

#[gpui::test]
fn exporting_works_from_the_keyboard(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (workspace, cx) = fixture.open(cx);
    ready_to_export(&fixture, cx);
    press("escape", cx);
    click("open-export", cx);
    // From back to steps: the goal, the details, the inputs, and the three formats.
    for _ in 0..5 {
        press("tab", cx);
    }
    press("space", cx);
    assert!(is_shown("choice-zip", cx));
    press("shift-tab", cx);
    press("enter", cx);
    assert!(is_shown("choice-folder", cx));
    // The next part of the preview.
    for _ in 0..3 {
        press("tab", cx);
    }
    // The focus stays on a button that works.
    press("enter", cx);
    assert!(is_shown("part-1", cx));
    for part in ["part-2", "part-3", "part-4"] {
        press("enter", cx);
        assert!(is_shown(part, cx), "{part}");
    }
    press("enter", cx);
    assert!(is_shown("part-3", cx), "at the end it goes back");
    // The next part, the guide, and the confirmation.
    for _ in 0..3 {
        press("tab", cx);
    }
    press("space", cx);
    assert_eq!(to_do(cx), ["todo-confirmation"]);
    press("space", cx);
    press("tab", cx);
    press("enter", cx);
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    press("escape", cx);
    assert!(is_shown("pane-steps", cx));
    press("escape", cx);
    let is_library = |workspace: &Workspace| matches!(workspace.screen, Screen::Library(_));
    assert!(workspace.read_with(cx, |workspace, _| is_library(workspace)));
}

/// The IDs of the steps and of the events of each.
fn outline(fixture: &Fixture) -> Vec<(u32, Vec<u64>)> {
    let workflow = fixture.workflow();
    let steps = workflow.steps().iter();
    let events = |step: &Step| step.source_events.iter().map(|event| event.0).collect();
    steps.map(|step| (step.id.0, events(step))).collect()
}

#[gpui::test]
fn adjacent_steps_are_combined_and_split_and_both_survive_a_restart(cx: &mut TestAppContext) {
    use Decision::{NeedsReview, Reviewed};
    let fixture = sharing_clicks();
    let journal = fixture.journal();
    let (_, window) = fixture.open(cx);
    ready_to_export(&fixture, window);
    assert!(is_shown("export-to", window));
    press("escape", window);
    click("step-0", window);
    // One event cannot be split, and there is nothing before the first step.
    assert!(is_shown("no-split", window) && !is_shown("combine-previous", window));

    click("combine-next", window);
    wait_for_save(window);
    assert_eq!(outline(&fixture), [(1, vec![1, 2]), (3, vec![3])]);
    assert_eq!(fixture.decisions(), [NeedsReview, Reviewed]);
    let instruction = fixture.step(0).authored().instruction.clone();
    assert_eq!(
        instruction,
        "Click “Approve” (button). Click “Approve” (button)"
    );
    assert!(is_shown("image-before", window) && is_shown("image-after", window));
    click("open-export", window);
    assert_eq!(to_do(window), ["todo-decisions", "todo-confirmation"]);

    let mut restarted = cx.new_app();
    let (_, window) = fixture.open(&mut restarted);
    assert!(!is_shown("undo", window), "undo ends with the session");
    click("split-1", window);
    wait_for_save(window);
    let split = [(4, vec![1]), (5, vec![2]), (3, vec![3])];
    assert_eq!(outline(&fixture), split);
    assert_eq!(fixture.decisions(), [NeedsReview, NeedsReview, Reviewed]);
    let instruction = fixture.step(1).authored().instruction.clone();
    assert_eq!(instruction, "Click “Approve” (button)");

    // IDs that were undone are not used again either.
    press("cmd-z", window);
    wait_for_save(window);
    assert_eq!(outline(&fixture), [(1, vec![1, 2]), (3, vec![3])]);
    let mut restarted = cx.new_app();
    let (_, window) = fixture.open(&mut restarted);
    click("split-1", window);
    wait_for_save(window);
    let split = [(6, vec![1]), (7, vec![2]), (3, vec![3])];
    assert_eq!(outline(&fixture), split);
    assert_eq!(fixture.journal(), journal);
}

#[gpui::test]
fn a_combined_step_shows_its_first_and_last_image(cx: &mut TestAppContext) {
    let fixture = Fixture::new(|recording| {
        let origin = ScreenPoint { x: 0., y: 0. };
        let none = Image::Unavailable(NoImage::NotInTime);
        let [first, middle, last] = [(900, 10), (1500, 20), (2500, 30)]
            .map(|(at_ms, shows)| screenshot(recording, at_ms, origin, 1., shows))
            .map(Image::Captured);
        record_click(recording, 1000, button(), first, none);
        record_click(recording, 2000, button(), middle, last);
        record_click(recording, 3000, button(), none, none);
    });
    let (workspace, cx) = fixture.open(cx);
    click("combine-next", cx);
    let images = |cx: &VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let Screen::Session(view) = &workspace.screen else {
                panic!("not opened");
            };
            view.read(cx).review().unwrap().read(cx).loaded_images()
        })
    };
    assert_eq!(images(cx), [1, 3]);
    // With a third step whose image is missing, that is said, and no other takes its place.
    click("combine-next", cx);
    assert_eq!(images(cx), [1]);
    assert!(is_shown("image-before", cx) && is_shown("no-image-after", cx));
    // Every event has its own boundary.
    assert!(is_shown("split-1", cx) && is_shown("split-2", cx));
}

#[gpui::test]
fn steps_are_moved_and_keep_their_recorded_position(cx: &mut TestAppContext) {
    use Decision::{NeedsReview, Reviewed};
    let fixture = Fixture::three_clicks();
    let journal = fixture.journal();
    let (_, cx) = fixture.open(cx);
    ready_to_export(&fixture, cx);
    press("escape", cx);
    click("step-2", cx);
    assert!(is_shown("no-move-down", cx));
    click("move-up", cx);
    wait_for_save(cx);
    let moved = [(1, vec![1]), (3, vec![3]), (2, vec![2])];
    assert_eq!(outline(&fixture), moved);
    assert_eq!(fixture.decisions(), [Reviewed, NeedsReview, Reviewed]);

    // From the keyboard, which stops at either end.
    click("step-1", cx);
    for _ in 0..3 {
        press("alt-up", cx);
    }
    assert!(is_shown("no-move-up", cx));
    wait_for_save(cx);
    let moved = [(3, vec![3]), (1, vec![1]), (2, vec![2])];
    assert_eq!(outline(&fixture), moved);
    assert_eq!(
        crate::review::origin(&fixture.step(0)),
        "Recorded position 3"
    );
    assert_eq!(fixture.journal(), journal);

    press("cmd-z", cx);
    press("cmd-z", cx);
    wait_for_save(cx);
    assert_eq!(
        outline(&fixture),
        [(1, vec![1]), (2, vec![2]), (3, vec![3])]
    );
}

#[gpui::test]
fn an_added_step_is_human_authored_and_stays_apart(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (_, cx) = fixture.open(cx);
    click("add-step", cx);
    assert!(is_shown("human-authored", cx) && !is_shown("facts", cx));
    assert!(!is_shown("mark-reviewed", cx), "it says nothing yet");
    // The instruction has the focus.
    cx.simulate_input("Press Return");
    click("mark-reviewed", cx);
    wait_for_save(cx);
    let step = fixture.step(1);
    assert_eq!((step.id.0, step.source_events.len()), (4, 0));
    assert_eq!(step.authored().instruction, "Press Return");
    assert!(step.is_human_authored());
    assert_eq!(crate::review::origin(&step), "Human-authored");

    // It cannot be made to look as if it had been recorded.
    assert!(is_shown("mixed", cx) && is_shown("no-split", cx));
    assert!(is_shown("no-combine-previous", cx) && is_shown("no-combine-next", cx));
    click("add-step", cx);
    cx.simulate_input("Wait");
    click("combine-previous", cx);
    assert!(is_shown("human-authored", cx));
    wait_for_save(cx);
    assert_eq!(fixture.step(1).authored().instruction, "Press Return. Wait");
}

#[gpui::test]
fn everything_but_the_permanent_changes_can_be_undone(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    let original = fixture.workflow();
    assert!(!is_shown("undo", cx));

    write("field-goal", "A slot is booked", cx);
    write("field-title", "First", cx);
    wait_for_save(cx);
    cx.simulate_input(" and more");
    wait_for_save(cx);
    click("exclude", cx);
    click("combine-next", cx);
    click("split-1", cx);
    click("move-down", cx);
    click("add-step", cx);
    for _ in 0..4 {
        press("cmd-z", cx);
    }
    wait_for_save(cx);
    assert_eq!(
        outline(&fixture),
        [(1, vec![1]), (2, vec![2]), (3, vec![3])]
    );
    assert_eq!(fixture.decisions()[0], Decision::Excluded);
    click("undo", cx);
    assert!(is_shown("exclude", cx));

    // The focus stays in the field, which shows the earlier text and can be typed in again.
    click("field-title", cx);
    press("cmd-z", cx);
    cx.simulate_input("!");
    wait_for_save(cx);
    let title = |fixture: &Fixture| fixture.step(0).authored().title.clone();
    assert_eq!(title(&fixture).as_deref(), Some("First!"));
    for _ in 0..3 {
        click("undo", cx);
    }
    assert!(!is_shown("undo", cx));
    // There is nothing left, which does no harm.
    press("cmd-z", cx);
    wait_for_save(cx);
    let workflow = fixture.workflow();
    assert_eq!(workflow.steps(), original.steps());
    assert_eq!(workflow.goal, None);
}

#[gpui::test]
fn undo_brings_back_nothing_that_was_redacted_or_deleted(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let has = |text: &str| {
        let stored = everything_stored(&fixture);
        stored
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    };
    let (_, cx) = fixture.open(cx);
    write("field-rationale", "Due", cx);
    write("field-title", "Appro", cx);
    wait_for_save(cx);
    cx.simulate_input("ve");
    click("combine-next", cx);

    click("redact-before", cx);
    click("add-area", cx);
    assert!(is_shown("structure-later", cx) && !is_shown("undo", cx));
    press("cmd-z", cx);
    assert!(is_shown("area-0", cx), "the marked areas stay");
    click("apply-redaction", cx);
    cx.simulate_prompt_answer("Apply redaction");
    cx.run_until_parked();
    let left = assets(&fixture);
    assert!(!left.contains(&"asset-001.png".into()));

    click("step-1", cx);
    click("redact-text-label", cx);
    cx.simulate_input("Submit");
    click("apply-text", cx);
    cx.simulate_prompt_answer("Replace text");
    cx.run_until_parked();
    click("delete-step", cx);
    cx.simulate_prompt_answer("Delete step");
    cx.run_until_parked();

    let mut count = 0;
    while is_shown("undo", cx) {
        click("undo", cx);
        wait_for_save(cx);
        assert!(!has("Appro") && !has("event-003"));
        assert_eq!(assets(&fixture), left);
        count += 1;
    }
    // The combination, the title and the rationale.
    assert_eq!(count, 3);
    assert_eq!(outline(&fixture), [(1, vec![1]), (2, vec![2])]);
    let step = fixture.step(0);
    assert_eq!(step.authored().rationale, None);
    assert_eq!(step.authored().instruction, "Click “Submit” (button)");
    assert_eq!(fixture.decisions(), [Decision::NeedsReview; 2]);
}

#[gpui::test]
fn undo_waits_while_a_replacement_is_being_typed(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    click("combine-next", cx);
    click("step-1", cx);
    wait_for_save(cx);
    let before = fixture.workflow();
    assert!(is_shown("undo", cx));

    click("redact-text-label", cx);
    cx.simulate_input("Submti");
    assert!(!is_shown("undo", cx));
    press("cmd-z", cx);
    wait_for_save(cx);
    assert!(is_shown("field-replacement", cx));
    assert_eq!(fixture.workflow(), before);

    // What was typed is still there, and is what gets applied.
    press("backspace", cx);
    press("backspace", cx);
    cx.simulate_input("it");
    click("apply-text", cx);
    cx.simulate_prompt_answer("Replace text");
    cx.run_until_parked();
    let instruction = fixture.step(1).authored().instruction.clone();
    assert_eq!(instruction, "Click “Submit” (button)");

    // It can be undone again as soon as the form is gone.
    click("undo", cx);
    wait_for_save(cx);
    assert_eq!(outline(&fixture).len(), 3);
}

#[gpui::test]
fn the_preview_shows_every_part_with_its_final_images(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    cx.simulate_resize(size(px(1280.), px(4000.)));
    click("open-export", cx);
    // Steps, screenshots, excluded steps, unresolved items and gates.
    assert!(is_shown("preview-later", cx) && is_shown("counts-3-unknown-0-0-0", cx));
    // A draft has images too.
    click("toggle-preview", cx);
    assert!(is_shown("counts-3-3-0-0-0", cx) && !is_shown("export-to", cx));
    click("next-part", cx);
    assert!(is_shown("preview-image", cx));
    click("toggle-preview", cx);
    assert!(!is_shown("guide", cx));
    click("toggle-details", cx);
    click("add-question", cx);
    cx.simulate_input("Who pays?");
    click("toggle-details", cx);
    click("back-to-steps", cx);
    click("step-2", cx);
    click("exclude", cx);
    click("step-0", cx);
    click("gate", cx);
    write("field-gate-name", "Confirm", cx);
    write("field-gate-instruction", "Ask", cx);
    ready_to_export(&fixture, cx);
    assert!(is_shown("guide", cx) && !is_shown("preview-image", cx));

    // They are those of the bundle.
    let outside = tempfile::tempdir().unwrap();
    let bundle = outside.path().join("bundle");
    export_to(&bundle, cx);
    let manifest = fs::read_to_string(bundle.join("manifest.json")).unwrap();
    let count = |name: &str| {
        let (_, rest) = manifest.split_once(&format!("\"{name}\": ")).unwrap();
        rest.chars().next().unwrap().to_digit(10).unwrap()
    };
    let counts = [
        "steps",
        "screenshots",
        "excludedSteps",
        "unresolvedItems",
        "approvalGates",
    ]
    .map(count);
    assert_eq!(counts, [2, 3, 1, 1, 1]);
    assert!(is_shown("counts-2-3-1-1-1", cx));
    click("next-part", cx);
    assert!(is_shown("part-1", cx) && is_shown("preview-image", cx));
    click("previous-part", cx);
    assert!(is_shown("part-0", cx) && !is_shown("preview-image", cx));
}

#[gpui::test]
fn a_problem_is_named_before_and_after_choosing_a_folder(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    ready_to_export(&fixture, cx);
    let image = fixture.dir().join("assets/asset-002.png");
    let content = fs::read(&image).unwrap();
    fs::remove_file(&image).unwrap();
    let outside = tempfile::tempdir().unwrap();
    export_to(&outside.path().join("bundle"), cx);
    assert!(is_shown("not-exported", cx) && is_shown("preview-problem", cx));
    assert!(is_shown("counts-3-unknown-0-0-0", cx) && !is_shown("export-to", cx));
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);

    fs::write(&image, content).unwrap();
    click("check-again", cx);
    assert!(!is_shown("preview-problem", cx) && is_shown("export-to", cx));
}

#[gpui::test]
fn an_earlier_export_is_replaced_only_after_asking_and_shown_in_finder(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let mac = Arc::new(FakeMac::default());
    let (_, cx) = fixture.open_on(mac.clone(), cx);
    ready_to_export(&fixture, cx);
    let outside = tempfile::tempdir().unwrap();
    let bundle = outside.path().join("bundle");
    export_to(&bundle, cx);
    assert!(is_shown("exported", cx));
    click("reveal", cx);
    assert_eq!(mac.state().revealed, std::slice::from_ref(&bundle));

    write("field-goal", "Two slots are booked", cx);
    click("confirm", cx);
    wait_for_save(cx);
    let goal = || {
        let guide = fs::read_to_string(bundle.join("workflow.md")).unwrap();
        guide.lines().next().unwrap().to_owned()
    };
    export_to(&bundle, cx);
    let (question, detail) = cx.pending_prompt().unwrap();
    assert_eq!(question, "Replace the earlier export?");
    assert!(detail.contains("bundle") && detail.contains("cannot be undone"));
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(goal(), "# A slot is booked");
    assert!(is_shown("export-to", cx) && !is_shown("exported", cx));

    export_to(&bundle, cx);
    cx.simulate_prompt_answer("Replace export");
    cx.run_until_parked();
    assert!(is_shown("exported", cx));
    assert_eq!(goal(), "# Two slots are booked");

    // Not without looking whether it is still there.
    fs::rename(&bundle, outside.path().join("moved")).unwrap();
    click("reveal", cx);
    assert_eq!(mac.state().revealed.len(), 1);

    // An unrelated folder is not even asked about.
    let mine = outside.path().join("mine");
    fs::create_dir(&mine).unwrap();
    export_to(&mine, cx);
    assert!(!cx.has_pending_prompt() && is_shown("not-exported", cx));
}

#[gpui::test]
fn the_same_review_is_exported_as_a_zip_or_as_text(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let mac = Arc::new(FakeMac::default());
    let (_, cx) = fixture.open_on(mac.clone(), cx);
    ready_to_export(&fixture, cx);
    click("next-part", cx);
    assert!(is_shown("choice-folder", cx) && is_shown("preview-image", cx));
    let outside = tempfile::tempdir().unwrap();
    for (format, choice, extension) in [
        ("format-zip", "choice-zip", "zip"),
        ("format-text", "choice-text", "md"),
    ] {
        click(format, cx);
        assert!(is_shown(choice, cx));
        // The part stays, and the confirmation holds. Only text has no images.
        assert!(is_shown("part-1", cx) && to_do(cx).is_empty());
        assert_eq!(is_shown("preview-image", cx), extension == "zip");

        // The name gets its ending, and what is there with that name is safe.
        let file = outside.path().join(format!("export.{extension}"));
        fs::write(&file, "mine").unwrap();
        export_to(&outside.path().join("export"), cx);
        assert!(is_shown("not-exported", cx) && !cx.has_pending_prompt());
        assert_eq!(fs::read(&file).unwrap(), b"mine");
        fs::remove_file(&file).unwrap();

        export_to(&file, cx);
        assert!(is_shown("exported", cx));
        assert_eq!(state(&fixture), SessionState::Completed);
        click("reveal", cx);
        assert_eq!(mac.state().revealed.last(), Some(&file));
        export_to(&file, cx);
        let (question, _) = cx.pending_prompt().unwrap();
        assert_eq!(question, "Replace the earlier export?");
        cx.simulate_prompt_answer("Replace export");
        cx.run_until_parked();
        assert!(is_shown("exported", cx));
    }
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 2);
    let text = fs::read_to_string(outside.path().join("export.md")).unwrap();
    assert!(text.starts_with("# A slot is booked\n") && text.contains("Image left out"));

    // What was said about the last one is not about another format.
    click("format-folder", cx);
    assert!(!is_shown("exported", cx) && is_shown("preview-image", cx));
    // Without everything reviewed there is no export in any format.
    click("confirm", cx);
    for format in ["format-folder", "format-zip", "format-text"] {
        click(format, cx);
        assert!(is_shown("export-unavailable", cx) && !is_shown("export-to", cx));
    }
}

#[gpui::test]
fn an_export_can_be_cancelled(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (workspace, cx) = fixture.open(cx);
    ready_to_export(&fixture, cx);
    let outside = tempfile::tempdir().unwrap();
    let bundle = outside.path().join("bundle");
    click("export-to", cx);
    cx.simulate_new_path_selection(|_| Some(bundle.clone()));
    let mut steps = 0;
    while !is_shown("cancel-export", cx) {
        assert!(cx.executor().tick(), "it is over");
        cx.refresh().unwrap();
        steps += 1;
        assert!(steps < 100);
    }
    // A simulated click would let the export finish before the button is released.
    workspace.update(cx, |workspace, cx| {
        let Screen::Session(view) = &workspace.screen else {
            panic!("not opened");
        };
        let review = view.read(cx).review().unwrap().clone();
        review.update(cx, |review, cx| review.cancel_export(cx));
    });
    cx.run_until_parked();
    assert!(is_shown("export-cancelled", cx) && is_shown("export-to", cx));
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    assert_eq!(state(&fixture), SessionState::Review);
}

#[gpui::test]
fn a_text_entry_cannot_be_hidden_by_regrouping(cx: &mut TestAppContext) {
    let fixture = Fixture::new(|recording| {
        let none = Image::Unavailable(NoImage::NotInTime);
        record_click(recording, 1000, button(), none, none);
        record_text_entry(recording, 2000, Some("Note"));
        record_click(recording, 3000, button(), none, none);
    });
    let (_, cx) = fixture.open(cx);
    assert!(is_shown("no-combine-next", cx) && is_shown("input-first", cx));
    click("step-1", cx);
    write("field-instruction", "Enter the reason", cx);
    assert!(!is_shown("input-first", cx));
    click("combine-previous", cx);
    click("combine-next", cx);
    wait_for_save(cx);
    assert_eq!(outline(&fixture), [(1, vec![1, 2, 3])]);

    // The second part has the text entry, and what the user wrote stayed with the first.
    click("split-1", cx);
    wait_for_save(cx);
    assert_eq!(outline(&fixture), [(4, vec![1]), (5, vec![2, 3])]);
    assert!(fixture.step(1).needs_input() && !fixture.step(0).needs_input());
}

#[gpui::test]
fn each_workflow_detail_is_undone_by_itself(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (_, cx) = fixture.open(cx);
    cx.simulate_resize(size(px(1280.), px(5000.)));
    click("toggle-details", cx);
    for text in ["Who pays?", "Why?"] {
        click("add-question", cx);
        cx.simulate_input(text);
    }
    wait_for_save(cx);
    cx.simulate_input(" Really");
    press("cmd-z", cx);
    // The focus is still in the same field.
    cx.simulate_input("!");
    wait_for_save(cx);
    let questions = |fixture: &Fixture| fixture.workflow().details().questions.clone();
    assert_eq!(questions(&fixture), ["Who pays?", "Why?!"]);

    click("remove-question-1", cx);
    click("undo", cx);
    assert!(is_shown("field-question-1", cx));
    for _ in 0..2 {
        press("cmd-z", cx);
    }
    wait_for_save(cx);
    assert_eq!(questions(&fixture), ["Who pays?"]);

    click("add-branch-note", cx);
    cx.simulate_input("No slot");
    wait_for_save(cx);
    assert_eq!(fixture.step(0).authored().branch_notes.len(), 1);
    press("cmd-z", cx);
    wait_for_save(cx);
    assert!(fixture.step(0).authored().branch_notes.is_empty());
    assert_eq!(questions(&fixture), ["Who pays?"]);
}

#[gpui::test]
fn workflow_details_and_branch_notes_can_be_undone(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (_, cx) = fixture.open(cx);
    cx.simulate_resize(size(px(1280.), px(5000.)));
    click("toggle-details", cx);
    click("add-question", cx);
    cx.simulate_input("Who pays?");
    wait_for_save(cx);
    cx.simulate_input(" When?");
    click("add-branch-note", cx);
    cx.simulate_input("No slot is free");
    write("field-branch-then-0", "Wait", cx);
    click("remove-branch-note-1", cx);
    click("undo", cx);
    let notes = |fixture: &Fixture| fixture.step(0).authored().branch_notes.clone();
    wait_for_save(cx);
    assert_eq!(notes(&fixture)[0].outcome, "Wait");

    // Each text is undone by itself, and the focus stays where it was.
    click("field-branch-if-0", cx);
    press("cmd-z", cx);
    cx.simulate_input("!");
    wait_for_save(cx);
    let [note] = &notes(&fixture)[..] else {
        panic!("not one note");
    };
    assert_eq!((&*note.condition, &*note.outcome), ("No slot is free!", ""));
    press("cmd-z", cx);
    press("cmd-z", cx);
    assert!(!is_shown("field-branch-if-0", cx));

    // Also if the details were hidden meanwhile.
    click("toggle-details", cx);
    press("cmd-z", cx);
    wait_for_save(cx);
    assert!(is_shown("field-question-0", cx));
    assert_eq!(fixture.workflow().details().questions, ["Who pays?"]);
    click("undo", cx);
    wait_for_save(cx);
    assert!(fixture.workflow().details().questions.is_empty());
    assert!(!is_shown("undo", cx) && !is_shown("field-question-0", cx));
}

fn parameters(fixture: &Fixture) -> Vec<Parameter> {
    fixture.workflow().details().parameters.clone()
}

#[gpui::test]
fn inputs_of_every_type_are_created_edited_and_removed(cx: &mut TestAppContext) {
    let fixture = Fixture::three_clicks();
    let (_, window) = fixture.open(cx);
    window.simulate_resize(size(px(1280.), px(9000.)));
    assert!(!is_shown("add-input", window));
    click("toggle-inputs", window);
    let types = [
        ("text", "field-input-description-0", "input-type-0-Text"),
        ("count", "field-input-description-1", "input-type-1-Number"),
        ("date", "field-input-description-2", "input-type-2-Date"),
        ("time", "field-input-description-3", "input-type-3-Time"),
        ("length", "field-input-description-4", "input-type-4-Choice"),
        ("paid", "field-input-description-5", "input-type-5-Yes/no"),
    ];
    for (name, description, kind) in types {
        click("add-input", window);
        // The name has the focus already.
        window.simulate_input(name);
        write(description, "What it is", window);
        click(kind, window);
    }
    click("input-required-1", window);
    assert!(is_shown("input-flaws-4", window), "a choice needs options");
    for text in ["30 minutes", "", "60 minutes"] {
        click("add-option-to-input-5", window);
        window.simulate_input(text);
    }
    click("remove-option-2-of-input-5", window);
    assert!(!is_shown("input-flaws-4", window));

    // An example counts only once it is confirmed, exactly as it is.
    assert!(!is_shown("input-safe-2", window));
    write("field-input-example-2", "5 May", window);
    assert!(is_shown("input-flaws-2", window));
    click("input-safe-2", window);
    assert!(!is_shown("input-flaws-2", window));
    write("field-input-example-2", "6 May", window);
    assert!(is_shown("input-flaws-2", window));
    click("input-safe-2", window);
    click("back", window);

    let saved = parameters(&fixture);
    let kinds: Vec<_> = saved.iter().map(|parameter| parameter.kind).collect();
    assert_eq!(kinds, ParameterType::ALL);
    let names: Vec<_> = saved.iter().map(|parameter| &*parameter.name).collect();
    assert_eq!(names, types.map(|(name, ..)| name));
    let required = saved.iter().map(|parameter| parameter.is_required);
    assert!(required.eq([true, false, true, true, true, true]));
    assert_eq!(saved[4].options, ["30 minutes", "60 minutes"]);
    assert!(saved[2].example == "6 May" && saved[2].is_example_safe);

    // They are shown again, and removing one keeps the rest as they are.
    let mut restarted = cx.new_app();
    let (_, window) = fixture.open(&mut restarted);
    window.simulate_resize(size(px(1280.), px(9000.)));
    click("toggle-inputs", window);
    click("remove-input-1", window);
    write("field-input-description-0", "How many", window);
    wait_for_save(window);
    let changed = parameters(&fixture);
    assert_eq!(changed[0].description, "How many");
    assert_eq!(changed[1..], saved[2..]);
    // Each edit is undone by itself, and removing as well.
    for _ in 0..2 {
        press("cmd-z", window);
    }
    wait_for_save(window);
    assert_eq!(parameters(&fixture), saved);
    assert!(is_shown("remove-input-6", window));
}

#[gpui::test]
fn a_text_entry_is_linked_to_an_input_and_follows_its_name(cx: &mut TestAppContext) {
    let fixture = Fixture::new(|recording| {
        record_text_entry(recording, 1000, Some("Date"));
        record_click(
            recording,
            2000,
            button(),
            Image::Unavailable(NoImage::NotInTime),
            Image::Unavailable(NoImage::NotInTime),
        );
    });
    let (_, cx) = fixture.open(cx);
    cx.simulate_resize(size(px(1280.), px(6000.)));
    write("field-goal", "A slot is booked", cx);
    assert!(!is_shown("mark-reviewed", cx) && !is_shown("link-input-1", cx));
    click("new-input", cx);
    cx.simulate_input("date");
    write("field-input-description-0", "The day of the visit", cx);
    click("link-input-1", cx);
    assert!(!is_shown("link-input-1", cx), "it is linked");
    click("mark-reviewed", cx);
    click("step-1", cx);
    assert!(!is_shown("new-input", cx), "no text was entered here");
    click("mark-reviewed", cx);
    wait_for_save(cx);
    let instruction = |fixture: &Fixture| fixture.step(0).authored().instruction.clone();
    assert_eq!(instruction(&fixture), "Enter {{date}}.");

    click("open-export", cx);
    assert_eq!(to_do(cx), ["todo-confirmation"]);
    click("confirm", cx);
    assert!(is_shown("export-to", cx));
    // A change of an input asks for the confirmation again, but not for the steps.
    click("input-required-0", cx);
    assert_eq!(to_do(cx), ["todo-confirmation"]);
    // Another input with the same name.
    click("add-input", cx);
    cx.simulate_input("Date");
    write("field-input-description-1", "Another", cx);
    assert_eq!(to_do(cx), ["todo-inputs", "todo-confirmation"]);
    assert!(is_shown("input-flaws-0", cx) && is_shown("input-flaws-1", cx));
    assert!(!is_shown("export-to", cx) && !is_shown("confirm", cx));
    click("remove-input-2", cx);
    assert_eq!(to_do(cx), ["todo-confirmation"]);

    // A new name is reported until the steps have it too, and those need review again.
    write("field-input-name-0", "day", cx);
    assert_eq!(to_do(cx), ["todo-inputs", "todo-confirmation"]);
    assert!(is_shown("unknown-inputs", cx));
    click("update-input-1", cx);
    assert!(!is_shown("unknown-inputs", cx) && !is_shown("update-input-1", cx));
    assert_eq!(to_do(cx), ["todo-decisions", "todo-confirmation"]);
    wait_for_save(cx);
    assert_eq!(instruction(&fixture), "Enter {{day}}.");
    assert_eq!(
        fixture.decisions(),
        [Decision::NeedsReview, Decision::Reviewed]
    );

    // Without the input, what refers to it is named.
    click("remove-input-1", cx);
    let left = ["todo-decisions", "todo-inputs", "todo-confirmation"];
    assert_eq!(to_do(cx), left);
    assert!(is_shown("unknown-inputs", cx));
    click("back-to-steps", cx);
    for _ in 0..2 {
        click("undo", cx);
    }
    wait_for_save(cx);
    assert_eq!(instruction(&fixture), "Enter {{date}}.");
    assert_eq!(parameters(&fixture)[0].name, "day");
}
