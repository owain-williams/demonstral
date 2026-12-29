use std::{fs, path::Path, sync::Arc};

use demonstral_engine::{
    Action, Bounds, Image, Incomplete, IncompleteCause, Interaction, Label, LabelSource, Mapping,
    NoImage, Point, Scope, ScreenPoint, Screenshot, SecureFieldCheck, SessionAction, SessionState,
    Shot, Target, WindowContext,
};
use demonstral_model::{ApprovalGate, BranchNote, Decision, Parameter, ParameterType, Workflow};
use demonstral_platform::Permission;
use demonstral_policy::BlockedApp;
use demonstral_storage::{Recording, SessionStore};
use gpui::{
    HeadlessAppContext, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, Rgba, TestAppContext,
    VisualTestContext, WindowAppearance, size,
};
use gpui_platform_apple::AppleTextSystem;

use super::*;
use crate::{
    assets::{BrandAssets, fonts},
    system::fake::{FakeMac, services, window},
};

/// Opens the app's window on the given sessions folder, as starting the app does.
pub fn start<'a>(
    root: &Path,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    start_on(Arc::default(), root, cx)
}

pub fn start_on<'a>(
    mac: Arc<FakeMac>,
    root: &Path,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    // Sessions are read and written on real files.
    cx.executor().allow_parking();
    cx.update(crate::bind_keys);
    let services = services(root, mac);
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(services, window, cx));
    // GPUI tells about the focus only in an active window.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (workspace, cx)
}

pub fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not on screen"));
    cx.simulate_click(bounds.center(), Modifiers::default());
    cx.run_until_parked();
}

/// Presses and releases a key, which is what activates a focused button.
pub fn press(key: &'static str, cx: &mut VisualTestContext) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    cx.run_until_parked();
}

fn screen(workspace: &Entity<Workspace>, cx: &VisualTestContext) -> &'static str {
    workspace.read_with(cx, |workspace, _| match workspace.screen {
        Screen::Library(_) => "library",
        Screen::New(_) => "new",
        Screen::Session(_) => "session",
        Screen::Recording(_) => "recording",
    })
}

fn names(root: &Path) -> Vec<String> {
    let entries = SessionStore::new(root).list().unwrap();
    entries
        .into_iter()
        .map(|entry| entry.summary.unwrap().name)
        .collect()
}

#[gpui::test]
fn a_draft_can_be_created_reopened_and_deleted_after_a_restart(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (workspace, window) = start(root.path(), cx);
    click("new", window);
    assert_eq!(screen(&workspace, window), "new");

    // A name is required.
    click("create", window);
    assert_eq!(screen(&workspace, window), "new");
    assert!(names(root.path()).is_empty());

    // The name field has focus again, so typing goes there.
    window.simulate_input("Book a slot");
    click("create", window);
    assert_eq!(screen(&workspace, window), "session");
    assert_eq!(names(root.path()), ["Book a slot"]);

    let mut restarted = cx.new_app();
    let (workspace, window) = start(root.path(), &mut restarted);
    click("open-0", window);
    assert_eq!(screen(&workspace, window), "session");
    click("back", window);

    click("delete-0", window);
    assert_eq!(window.pending_prompt().unwrap().0, "Delete “Book a slot”?");
    window.simulate_prompt_answer("Cancel");
    window.run_until_parked();
    assert_eq!(names(root.path()), ["Book a slot"]);

    click("delete-0", window);
    window.simulate_prompt_answer("Delete");
    window.run_until_parked();
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    assert!(window.debug_bounds("delete-0").is_none());
}

#[gpui::test]
fn the_library_works_from_the_keyboard(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (workspace, cx) = start(root.path(), cx);
    press("cmd-n", cx);
    cx.simulate_input("Fist");
    press("left", cx);
    press("left", cx);
    cx.simulate_input("r");
    press("tab", cx);
    cx.simulate_input("A goal");
    press("enter", cx);
    assert_eq!(screen(&workspace, cx), "session");
    let store = SessionStore::new(root.path());
    let id = store.list().unwrap()[0].id;
    let session = store.open(id).unwrap();
    assert_eq!(session.summary.name, "First");
    assert_eq!(session.workflow.goal.as_deref(), Some("A goal"));

    press("escape", cx);
    assert_eq!(screen(&workspace, cx), "library");
    // It is where the session that was open can be opened again.
    press("enter", cx);
    assert_eq!(screen(&workspace, cx), "session");
    // On the button that goes back.
    press("space", cx);
    assert_eq!(screen(&workspace, cx), "library");
    // New, Open, Delete. Backwards from the first control wraps round to the last.
    press("shift-tab", cx);
    press("shift-tab", cx);
    press("enter", cx);
    assert!(cx.has_pending_prompt());
}

#[gpui::test]
fn a_damaged_session_does_not_block_the_others(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let damaged = store.create("Damaged", "").unwrap();
    let good = store.create("Good", "").unwrap();
    fs::write(
        root.path().join(damaged.to_string()).join("session.json"),
        "{",
    )
    .unwrap();
    // Reads fine in the library, but not when opened.
    let half = store.create("Half", "").unwrap();
    fs::write(
        root.path().join(half.to_string()).join("workflow.json"),
        "{",
    )
    .unwrap();

    let position = |id| store.list().unwrap().iter().position(|e| e.id == id);
    let selector = |id| match position(id) {
        Some(0) => "open-0",
        Some(1) => "open-1",
        _ => "open-2",
    };
    let (workspace, cx) = start(root.path(), cx);
    assert!(cx.debug_bounds(selector(damaged)).is_none());
    for (id, opens) in [(half, false), (good, true)] {
        click(selector(id), cx);
        workspace.read_with(cx, |workspace, cx| {
            let Screen::Session(view) = &workspace.screen else {
                panic!("not opened");
            };
            assert_eq!(view.read(cx).opened(), Some(opens));
        });
        click("back", cx);
    }
}

#[gpui::test]
fn leaving_setup_makes_a_ready_session_a_draft_again(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = store.create("Draft", "").unwrap();
    let mac = Arc::new(FakeMac::default());
    mac.state().granted = Permission::ALL.to_vec();
    mac.state().windows = vec![window(1, "com.apple.Notes", "Notes", "Shopping")];
    cx.executor().allow_parking();
    let services = services(root.path(), mac.clone());
    let (_, cx) = cx.add_window_view(|window, cx| Workspace::new(services, window, cx));
    cx.simulate_resize(size(px(960.), px(3000.)));
    cx.run_until_parked();
    let state = || store.open(id).unwrap().summary.state;

    click("open-0", cx);
    click("window-1", cx);
    assert_eq!(state(), SessionState::Ready);
    assert_eq!(mac.outlines().len(), 1);
    click("back", cx);
    assert_eq!(state(), SessionState::Draft);
    assert!(mac.outlines().is_empty());
}

/// Clicks in a made-up window of 640 by 480 points on a Retina display, with a grey bar at the
/// top and a dark button at (60, 120).
fn record_synthetic_steps(recording: &mut Recording) {
    const SIZE: (u32, u32) = (1280, 960);
    let button = Bounds {
        x: 60.,
        y: 120.,
        width: 120.,
        height: 32.,
    };
    let screenshot = |recording: &mut Recording, at_ms, has_result: bool| {
        let mut pixels = Vec::new();
        for (y, x) in (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (y / 2, x / 2))) {
            let is_button = (60..180).contains(&x) && (120..152).contains(&y);
            let is_result = has_result && (60..500).contains(&x) && (200..320).contains(&y);
            let shade = match () {
                () if is_button => 60,
                () if is_result => 170,
                () if y < 28 => 210,
                () => 240,
            };
            pixels.extend([shade, shade, shade, 255]);
        }
        let shot = Shot {
            scope: Scope::Window(1),
            width: SIZE.0,
            height: SIZE.1,
            mapping: Mapping {
                origin: ScreenPoint { x: -900., y: 42. },
                scale: 2.,
            },
            window: ScreenPoint { x: -900., y: 42. },
            pixels,
        };
        Screenshot {
            asset: recording.save_shot(&shot).unwrap(),
            scope: shot.scope,
            taken_from_ms: at_ms,
            taken_until_ms: at_ms,
            width: shot.width,
            height: shot.height,
            mapping: shot.mapping,
            window: Some(shot.window),
        }
    };
    let window = WindowContext {
        app: Some("Fixture".into()),
        title: Some("Fixture Controls".into()),
        number: 1,
    };
    for index in 0..12 {
        let at_ms = 4200 + index * 6100;
        let is_fallback = index == 3;
        let target = if is_fallback {
            Target::Fallback {
                at: Point { x: 300., y: 40. },
                secure_field_check: SecureFieldCheck::Unavailable,
            }
        } else {
            Target::Accessibility {
                role: "AXButton".into(),
                label: Some(Label {
                    text: "Approve".into(),
                    source: Some(LabelSource::Title),
                }),
                bounds: Some(button),
            }
        };
        let click = Interaction {
            window: window.clone(),
            target,
            before: Image::Captured(screenshot(recording, at_ms - 300, false)),
            after: Image::DidNotSettle(screenshot(recording, at_ms + 900, true)),
        };
        recording
            .append(at_ms, Action::Click(Box::new(click)), vec![])
            .unwrap();
    }
}

/// Renders every screen off screen in both appearances. Needs a Metal device but no
/// macOS permission. Set `DEMONSTRAL_RENDER_DIR` to keep the images.
#[test]
#[ignore = "needs a Metal GPU, which CI runners may not provide"]
fn renders_in_light_and_dark() {
    let empty = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let recorded = |name: &str| {
        let id = store.create(name, "Find a free 30-minute slot").unwrap();
        store.transition(id, SessionAction::MakeReady).unwrap();
        (id, store.start_recording(id).unwrap())
    };
    let damaged = store.create("Damaged", "").unwrap();
    fs::write(
        root.path().join(damaged.to_string()).join("session.json"),
        "{",
    )
    .unwrap();
    let draft = store.create("Order office supplies", "").unwrap();
    let (reviewed, recording) = recorded(
        "Reschedule an appointment for a customer who can no longer attend at the time they \
         first chose",
    );
    recording.finish(9).unwrap();
    let mut workflow = Workflow::new(Some("Move the appointment to a free slot".into()));
    workflow.add_step("Open the appointment", vec![]);
    workflow.add_step("Choose another date", vec![]);
    store.save_workflow(reviewed, &workflow).unwrap();
    let (review, mut recording) = recorded("Approve a refund");
    record_synthetic_steps(&mut recording);
    recording.finish(90_000).unwrap();
    let mut workflow = store.open(review).unwrap().workflow;
    let steps: Vec<_> = workflow.steps().iter().map(|step| step.id).collect();
    workflow.edit_step(steps[0], |step| {
        step.title = Some("Approve the refund".into());
        step.rationale = Some(
            "The customer was charged twice, and the second charge has to go back before the \
             end of the month."
                .into(),
        );
        step.expected_outcome = Some("The status changes to Approved".into());
        step.observed_outcome = Some("The status changed to Approved".into());
        step.branch_notes.push(BranchNote {
            condition: "The refund was already made".into(),
            outcome: "Stop, and tell the customer when it was made".into(),
        });
        step.approval_gate = Some(ApprovalGate {
            name: "Confirm the amount".into(),
            instruction: "Ask the account holder to confirm the amount".into(),
        });
    });
    workflow.edit_details(|details| {
        details.trigger = Some("A customer reports that they were charged twice".into());
        details.questions = vec![
            "Who approves an amount above the usual limit?".into(),
            "What if the account is closed?".into(),
        ];
        details.parameters = vec![
            Parameter {
                name: "refund reason".into(),
                kind: ParameterType::Choice,
                description: "Why the money goes back".into(),
                options: vec!["Charged twice".into(), "Cancelled".into()],
                example: "Charged twice".into(),
                is_example_safe: true,
                ..Parameter::default()
            },
            Parameter {
                name: "Refund reason".into(),
                kind: ParameterType::Date,
                example: "5 May".into(),
                ..Parameter::default()
            },
        ];
    });
    workflow.decide(steps[1], Decision::Reviewed).unwrap();
    workflow.decide(steps[2], Decision::Excluded).unwrap();
    store.save_workflow(review, &workflow).unwrap();
    let ready = {
        let (id, mut recording) = recorded("Approve a refund, reviewed");
        record_synthetic_steps(&mut recording);
        recording.finish(90_000).unwrap();
        let mut workflow = store.open(id).unwrap().workflow;
        let steps: Vec<_> = workflow.steps().iter().map(|step| step.id).collect();
        for step in steps {
            workflow.decide(step, Decision::Reviewed).unwrap();
        }
        assert!(workflow.confirm(true));
        store.save_workflow(id, &workflow).unwrap();
        id
    };
    let nothing = {
        let (id, recording) = recorded("Nothing happened");
        recording.finish(9).unwrap();
        id
    };
    let (interrupted, mut recording) = recorded("Book a dog park");
    let image = recording.save_image(b"png").unwrap();
    let action = Action::Checkpoint(Box::default());
    recording.append(10, action, vec![image]).unwrap();
    let label = Label {
        text: "Approve **bold** <b>tag</b> with a label that is far too long to fit on one line \
               of the list of steps, whatever its size"
            .into(),
        source: Some(LabelSource::Title),
    };
    for target in [
        Target::Accessibility {
            role: "AXPopUpButton".into(),
            label: Some(label),
            bounds: Some(Bounds {
                x: 20.,
                y: 40.,
                width: 80.,
                height: 30.,
            }),
        },
        Target::Fallback {
            at: Point { x: 12.5, y: 40. },
            secure_field_check: SecureFieldCheck::Unavailable,
        },
    ] {
        let action = Action::Click(Box::new(Interaction {
            window: WindowContext {
                app: Some("Fixture".into()),
                title: Some("Fixture Controls".into()),
                number: 1,
            },
            target,
            before: Image::Unavailable(NoImage::NotInTime),
            after: Image::DidNotSettle(Screenshot {
                asset: image,
                scope: Scope::Window(1),
                taken_from_ms: 6100,
                taken_until_ms: 6200,
                width: 1080,
                height: 1224,
                mapping: Mapping {
                    origin: ScreenPoint { x: 12., y: 42. },
                    scale: 2.,
                },
                window: Some(ScreenPoint { x: 12., y: 42. }),
            }),
        }));
        recording.append(4200, action, vec![]).unwrap();
    }
    recording
        .mark_incomplete(Incomplete {
            start_ms: 5000,
            end_ms: 9000,
            cause: IncompleteCause::QueueFull,
        })
        .unwrap();
    drop(recording);
    let assets = root.path().join(interrupted.to_string()).join("assets");
    fs::remove_file(assets.join("asset-001.png")).unwrap();

    let mac = Arc::new(FakeMac::default());
    mac.state().windows = vec![
        window(1, "com.apple.Notes", "Notes", "Shopping"),
        window(
            2,
            "com.apple.Notes",
            "Notes",
            "A note with a title that is far too long to fit on one line of this window, whatever its size",
        ),
        window(3, "com.apple.Safari", "Safari", "Book a dog park"),
        window(4, "com.bitwarden.desktop", "Bitwarden", "Vault"),
        window(5, "com.example.Chat", "Chat", "General"),
    ];
    let blocked = BlockedApp {
        bundle_id: "com.example.Chat".into(),
        name: "Chat".into(),
    };
    services(root.path(), mac.clone())
        .blocked_apps
        .block(blocked)
        .unwrap();

    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(BrandAssets),
        gpui_platform::current_headless_renderer,
    );
    cx.update(|cx| cx.text_system().add_fonts(fonts()).unwrap());

    type Show = fn(&mut Workspace, SessionId, &mut Window, &mut Context<Workspace>);
    let session: Show = |workspace, id, window, cx| workspace.show_session(id, window, cx);
    let screens: [(&str, &Path, SessionId, Show); 23] = [
        ("empty", empty.path(), draft, |_, _, _, _| {}),
        ("library", root.path(), draft, |_, _, _, _| {}),
        ("new", root.path(), draft, |workspace, _, window, cx| {
            workspace.show_new(window, cx);
        }),
        ("draft", root.path(), draft, session),
        ("setup", root.path(), draft, session),
        ("reviewed", root.path(), reviewed, session),
        ("interrupted", root.path(), interrupted, session),
        ("damaged", root.path(), damaged, session),
        ("review", root.path(), review, session),
        ("review-fallback", root.path(), review, session),
        ("review-tall", root.path(), review, session),
        ("review-structure", root.path(), review, session),
        ("redact-image", root.path(), review, session),
        ("redact-text", root.path(), review, session),
        ("annotate-image", root.path(), review, session),
        ("annotated-image", root.path(), review, session),
        ("review-narrow", root.path(), review, session),
        ("export", root.path(), review, session),
        ("export-narrow", root.path(), review, session),
        ("export-preview", root.path(), review, session),
        ("export-ready", root.path(), ready, session),
        ("export-ready-narrow", root.path(), ready, session),
        ("review-empty", root.path(), nothing, session),
    ];
    for (name, root, id, show) in screens {
        // "draft" shows setup without permissions, "setup" with them and a window chosen.
        let is_setup = name == "setup";
        mac.state().granted = if is_setup {
            Permission::ALL.to_vec()
        } else {
            Vec::new()
        };
        let (width, height) = match name {
            "draft" | "setup" => (960., 1700.),
            "review" | "review-fallback" | "redact-image" | "redact-text" | "interrupted" => {
                (1280., 800.)
            }
            "annotate-image" | "annotated-image" => (1280., 1000.),
            "review-tall" => (1600., 4400.),
            "review-structure" => (1280., 1600.),
            "review-narrow" => (600., 2600.),
            "export" => (1280., 1250.),
            "export-narrow" => (600., 1480.),
            "export-preview" => (1280., 2850.),
            "export-ready" => (1280., 2250.),
            "export-ready-narrow" => (600., 3030.),
            _ => (960., 640.),
        };
        for (suffix, appearance) in [
            ("light", WindowAppearance::Light),
            ("dark", WindowAppearance::Dark),
        ] {
            let window = cx
                .open_window(size(px(width), px(height)), |window, cx| {
                    cx.new(|cx| {
                        let mut workspace = Workspace::new(services(root, mac.clone()), window, cx);
                        show(&mut workspace, id, window, cx);
                        workspace
                    })
                })
                .unwrap();
            // The logo and sessions load in the background, then draw on the next frame.
            cx.run_until_parked();
            if is_setup {
                cx.update_window(window.into(), |workspace, _, cx| {
                    let workspace = workspace.downcast::<Workspace>().unwrap();
                    let Screen::Session(view) = &workspace.read(cx).screen else {
                        panic!("not opened");
                    };
                    let setup = view.read(cx).setup().unwrap().clone();
                    setup.update(cx, |setup, cx| setup.toggle(1, cx));
                })
                .unwrap();
                cx.run_until_parked();
            }
            if let Some(what) = name.strip_prefix("redact-") {
                cx.update_window(window.into(), |workspace, window, cx| {
                    let workspace = workspace.downcast::<Workspace>().unwrap();
                    let Screen::Session(view) = &workspace.read(cx).screen else {
                        panic!("not opened");
                    };
                    let review = view.read(cx).review().unwrap().clone();
                    review.update(cx, |review, cx| match what {
                        "image" => review.mark_two_areas(window, cx),
                        _ => review.redact_first_label(window, cx),
                    });
                })
                .unwrap();
                cx.run_until_parked();
            }
            if name.starts_with("annotate") {
                cx.update_window(window.into(), |workspace, window, cx| {
                    let workspace = workspace.downcast::<Workspace>().unwrap();
                    let review = workspace.read(cx).review(cx).unwrap();
                    review.update(cx, |review, cx| {
                        review.annotate_everything(window, cx);
                        if name == "annotated-image" {
                            review.finish_annotating(window, cx);
                        }
                    });
                })
                .unwrap();
                cx.run_until_parked();
            }
            if name.starts_with("export") {
                cx.update_window(window.into(), |workspace, window, cx| {
                    let workspace = workspace.downcast::<Workspace>().unwrap();
                    let Screen::Session(view) = &workspace.read(cx).screen else {
                        panic!("not opened");
                    };
                    let review = view.read(cx).review().unwrap().clone();
                    review.update(cx, |review, cx| {
                        review.open_export(window, cx);
                        if name == "export-preview" {
                            review.toggle_preview(cx);
                        }
                    });
                })
                .unwrap();
                cx.run_until_parked();
                if name.starts_with("export-ready") {
                    cx.update_window(window.into(), |workspace, window, cx| {
                        let workspace = workspace.downcast::<Workspace>().unwrap();
                        let Screen::Session(view) = &workspace.read(cx).screen else {
                            panic!("not opened");
                        };
                        let review = view.read(cx).review().unwrap().clone();
                        review.update(cx, |review, cx| review.show_exported_step(window, cx));
                    })
                    .unwrap();
                    cx.run_until_parked();
                }
            }
            if name == "review-tall" || name == "review-structure" {
                cx.update_window(window.into(), |workspace, window, cx| {
                    let workspace = workspace.downcast::<Workspace>().unwrap();
                    let Screen::Session(view) = &workspace.read(cx).screen else {
                        panic!("not opened");
                    };
                    let review = view.read(cx).review().unwrap().clone();
                    review.update(cx, |review, cx| match name {
                        "review-tall" => review.open_written_details(),
                        _ => review.group_and_add(window, cx),
                    });
                })
                .unwrap();
                cx.run_until_parked();
            }
            if name == "review-fallback" {
                cx.update_window(window.into(), |workspace, window, cx| {
                    let workspace = workspace.downcast::<Workspace>().unwrap();
                    let Screen::Session(view) = &workspace.read(cx).screen else {
                        panic!("not opened");
                    };
                    let review = view.read(cx).review().unwrap().clone();
                    review.update(cx, |review, cx| review.select_index(3, cx));
                    let focus = review.read(cx).list_focus().clone();
                    window.focus(&focus, cx);
                })
                .unwrap();
                cx.run_until_parked();
            }
            cx.update_window(window.into(), |_, window, cx| {
                cx.set_global(CurrentAppearance(appearance));
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            let image = cx.capture_screenshot(window.into()).unwrap();
            if let Some(dir) = std::env::var_os("DEMONSTRAL_RENDER_DIR") {
                image
                    .save(Path::new(&dir).join(format!("{name}-{suffix}.png")))
                    .unwrap();
            }
            let corner = image.get_pixel(image.width() - 1, image.height() - 1).0;
            let expected: Rgba = theme::palette(appearance).background;
            for (actual, expected) in corner.into_iter().zip([expected.r, expected.g, expected.b]) {
                assert!((f32::from(actual) / 255. - expected).abs() < 0.01);
            }
        }
    }
}
