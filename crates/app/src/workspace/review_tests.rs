//! Reviewing a recording, through the real screens and real files.

use std::{
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command,
    thread,
    time::Duration,
};

use demonstral_engine::{
    Action, Bounds, Click, Image, Label, LabelSource, Mapping, NoImage, Point, Scope, ScreenPoint,
    Screenshot, SecureFieldCheck, SessionAction, SessionState, Shot, Target, WindowContext,
};
use demonstral_model::{Decision, Step, Workflow};
use demonstral_storage::{Recording, SessionStore};
use gpui::{Pixels, TestAppContext, VisualTestContext, size};

use super::{
    tests::{click, press, start},
    *,
};

/// The size of the recorded window, in points.
const WINDOW: (f64, f64) = (400., 300.);
const BUTTON: Bounds = Bounds {
    x: 40.,
    y: 90.,
    width: 80.,
    height: 30.,
};

struct Fixture {
    root: tempfile::TempDir,
    store: SessionStore,
    id: SessionId,
}

impl Fixture {
    /// A finished recording made by `record`.
    fn new(record: impl FnOnce(&mut Recording)) -> Self {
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
    fn open<'a>(
        &self,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        let (workspace, cx) = start(self.root.path(), cx);
        // Tall enough for every field to be on screen.
        cx.simulate_resize(size(px(1280.), px(2000.)));
        click("open-0", cx);
        (workspace, cx)
    }
}

fn button() -> Target {
    Target::Accessibility {
        role: "AXButton".into(),
        label: Some(Label {
            text: "Approve".into(),
            source: LabelSource::Title,
        }),
        bounds: Some(BUTTON),
    }
}

fn record_click(
    recording: &mut Recording,
    at_ms: u64,
    target: Target,
    before: Image,
    after: Image,
) {
    let click = Click {
        window: WindowContext {
            app: "Fixture".into(),
            title: Some("Fixture Controls".into()),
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

fn wait_for_save(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

fn write(field: &'static str, text: &str, cx: &mut VisualTestContext) {
    click(field, cx);
    press("cmd-a", cx);
    cx.simulate_input(text);
}

fn is_shown(selector: &'static str, cx: &mut VisualTestContext) -> bool {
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
    // one, so this takes slightly more than the 800 points the window opens with.
    cx.simulate_resize(size(px(1280.), px(840.)));
    cx.run_until_parked();
    let window = px(840.);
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

/// Three clicks. The first two share their image from before; the second has one of its own
/// from after.
fn sharing_an_image() -> Fixture {
    Fixture::new(|recording| {
        let origin = ScreenPoint { x: 0., y: 0. };
        for (at_ms, shows) in [(1000, 150), (3000, 160)] {
            let before = screenshot(recording, at_ms - 100, origin, 1., 100);
            let after = screenshot(recording, at_ms + 500, origin, 1., shows);
            let (before, after) = (Image::Captured(before), Image::Captured(after));
            record_click(recording, at_ms, button(), before, after);
        }
        let none = Image::Unavailable(NoImage::NotInTime);
        record_click(recording, 5000, button(), none, none);
    })
}

fn step_ids(fixture: &Fixture) -> Vec<u32> {
    let workflow = fixture.workflow();
    workflow.steps().iter().map(|step| step.id.0).collect()
}

fn images(fixture: &Fixture) -> usize {
    fs::read_dir(fixture.dir().join("assets")).unwrap().count()
}

fn answer(answer: &str, cx: &mut VisualTestContext) {
    cx.simulate_prompt_answer(answer);
    cx.run_until_parked();
}

#[gpui::test]
fn a_step_is_deleted_only_after_confirmation_and_for_good(cx: &mut TestAppContext) {
    let fixture = sharing_an_image();
    let journal = fixture.journal();
    let (_, window) = fixture.open(cx);
    assert_eq!(images(&fixture), 3);
    click("step-1", window);

    click("delete-step", window);
    let (title, detail) = window.pending_prompt().unwrap();
    assert!(title.starts_with("Delete step-002, "), "{title}");
    for promise in [
        "from Demonstral's storage",
        "cannot be undone",
        "Copies in backups are not affected",
        "not a forensic erasure",
    ] {
        assert!(detail.contains(promise), "{promise}");
    }
    answer("Cancel", window);
    assert_eq!(step_ids(&fixture), [1, 2, 3]);
    assert_eq!(fixture.journal(), journal);

    // An edit that is not saved yet is kept, also one of the step itself.
    click("step-0", window);
    write("field-title", "Approve", window);
    click("step-1", window);
    write("field-title", "Private", window);
    click("delete-step", window);
    answer("Delete step", window);
    assert_eq!(step_ids(&fixture), [1, 3]);
    assert_eq!(images(&fixture), 2);
    assert_eq!(fixture.step(0).authored().title.as_deref(), Some("Approve"));
    // The next step is selected.
    assert!(is_shown("no-image-before", window) && !is_shown("step-2", window));
    // The image that both used still shows.
    press("up", window);
    assert!(is_shown("image-before", window) && is_shown("image-after", window));
    assert!(!is_shown("no-image-before", window));

    // Neither a later edit nor a restart brings the step back.
    write("field-rationale", "It is due", window);
    wait_for_save(window);
    let mut restarted = cx.new_app();
    let (_, window) = fixture.open(&mut restarted);
    assert!(is_shown("step-1", window) && !is_shown("step-2", window));
    assert!(is_shown("image-before", window));
    assert_eq!(step_ids(&fixture), [1, 3]);
    assert!(!fixture.dir().join("deletion.json").exists());
}

#[gpui::test]
fn every_step_can_be_deleted_from_the_keyboard(cx: &mut TestAppContext) {
    let fixture = sharing_an_image();
    let (workspace, cx) = fixture.open(cx);
    click("step-2", cx);
    // Back from the list, past "Next undecided" if there is another, and "Back to library", to
    // the last control of the screen.
    for (left, stops) in [(2, 3), (1, 3), (0, 2)] {
        for _ in 0..stops {
            press("shift-tab", cx);
        }
        press("enter", cx);
        answer("Delete step", cx);
        assert_eq!(step_ids(&fixture).len(), left);
    }
    assert!(is_shown("empty", cx) && !is_shown("delete-step", cx));
    assert_eq!(images(&fixture), 0);
    // The focus is still somewhere, so shortcuts work.
    press("cmd-n", cx);
    assert!(workspace.read_with(cx, |workspace, _| matches!(
        workspace.screen,
        Screen::New(_)
    )));
}

#[gpui::test]
fn a_step_that_could_not_be_deleted_stays_and_says_so(cx: &mut TestAppContext) {
    let fixture = sharing_an_image();
    let set_mode = |path: PathBuf, mode| {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    };
    let (workspace, cx) = fixture.open(cx);
    set_mode(fixture.dir(), 0o500);
    click("delete-step", cx);
    // Leaving straight away does not hide the failure.
    cx.simulate_prompt_answer("Delete step");
    let is_deleting = |cx: &VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let Screen::Session(view) = &workspace.screen else {
                panic!("not opened");
            };
            view.read(cx).review().unwrap().read(cx).is_deleting()
        })
    };
    while !is_deleting(cx) {
        assert!(cx.executor().tick());
    }
    press("escape", cx);
    set_mode(fixture.dir(), 0o700);
    assert!(workspace.read_with(cx, |workspace, _| matches!(
        workspace.screen,
        Screen::Session(_)
    )));
    assert!(is_shown("not-deleted", cx) && is_shown("step-2", cx));
    assert_eq!(step_ids(&fixture), [1, 2, 3]);

    // Here it is gone, but its files are not.
    click("step-1", cx);
    set_mode(fixture.dir().join("assets"), 0o500);
    click("delete-step", cx);
    answer("Delete step", cx);
    assert!(!is_shown("not-deleted", cx) && !is_shown("step-2", cx));
    assert!(is_shown("explain", cx));
    assert_eq!(images(&fixture), 3);
    // Edits are saved all the same, and the notice stays.
    write("field-title", "Approve", cx);
    wait_for_save(cx);
    assert!(!is_shown("save-again", cx) && is_shown("explain", cx));
    let title = fixture.step(1).authored().title.clone();
    assert_eq!(title.as_deref(), Some("Approve"));
    set_mode(fixture.dir().join("assets"), 0o700);
    write("field-title", "Approve it", cx);
    wait_for_save(cx);
    assert!(!is_shown("explain", cx));
    assert_eq!(images(&fixture), 2);
}
