//! Recording from Start to review, through the real screens and real files.

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, sync::Arc, time::Duration};

use demonstral_engine::{
    Action, Bounds, Button, CutShort, Extent, Gap, Image, IncompleteCause, Interaction,
    Interruption, Label, LabelSource, Mapping, NoImage, PauseReason, Place, Scope, ScreenArea,
    ScreenPoint, Screenshot, SessionAction, SessionState, SuspendReason, Target, WindowContext,
};
use demonstral_model::AssetId;
use demonstral_platform::{Focused, Found, Input, Missed, NoShot, Permission};
use demonstral_policy::{BlockedApp, Focus, Surroundings, WindowOwnership};
use demonstral_storage::{Session, SessionId, SessionStore, Status};
use gpui::{
    HeadlessAppContext, Modifiers, MouseButton, TestAppContext, VisualTestContext,
    WindowAppearance, size,
};
use gpui_platform_apple::AppleTextSystem;

use super::{tests::press, *};
use crate::{
    assets::{BrandAssets, fonts},
    system::fake::{FakeMac, press_shortcut, services, window},
};

pub(super) struct Test {
    root: tempfile::TempDir,
    store: SessionStore,
    id: SessionId,
    pub(super) mac: Arc<FakeMac>,
    workspace: Entity<Workspace>,
    pub(super) main: VisualTestContext,
}

impl Test {
    /// A draft with a window chosen, so that Start is possible.
    fn ready(cx: &mut TestAppContext) -> Self {
        Self::ready_for(
            "Book a slot",
            window(1, "com.apple.Notes", "Notes", "Shopping"),
            cx,
        )
    }

    pub(super) fn ready_for(name: &str, window: AppWindow, cx: &mut TestAppContext) -> Self {
        let mut test = Self::draft(name, window, cx);
        test.click("open-0");
        test.click("window-1");
        test
    }

    /// The library with a draft, and one window open in another app.
    fn draft(name: &str, window: AppWindow, cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(crate::bind_keys);
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = store.create(name, "").unwrap();
        let mac = Arc::new(FakeMac::default());
        mac.state().granted = Permission::ALL.to_vec();
        mac.state().windows = vec![window];
        let services = services(root.path(), mac.clone());
        let handle = cx.add_window(|window, cx| Workspace::new(services, window, cx));
        let workspace = handle.root(cx).unwrap();
        let main = VisualTestContext::from_window(handle.into(), cx);
        main.simulate_resize(size(px(960.), px(3000.)));
        main.run_until_parked();
        Self {
            root,
            store,
            id,
            mac,
            workspace,
            main,
        }
    }

    /// Recording these windows. Uses no places on screen, which GPUI knows only in debug builds.
    pub(super) fn started_without_clicks(
        name: &str,
        windows: Vec<AppWindow>,
        cx: &mut TestAppContext,
    ) -> Self {
        let mut test = Self::draft(name, windows[0].clone(), cx);
        test.mac.state().windows = windows.clone();
        let (workspace, id) = (test.workspace.clone(), test.id);
        workspace.update_in(&mut test.main, |workspace, window, cx| {
            workspace.show_session(id, window, cx);
        });
        test.main.run_until_parked();
        let setup = workspace.read_with(&test.main, |workspace, cx| {
            let Screen::Session(view) = &workspace.screen else {
                panic!("not opened");
            };
            view.read(cx).setup().unwrap().clone()
        });
        setup.update(&mut test.main, |setup, cx| {
            for window in windows {
                setup.toggle(window.id, cx);
            }
        });
        test.main.run_until_parked();
        setup.update(&mut test.main, |setup, cx| setup.begin(cx));
        drop(setup);
        test.main.run_until_parked();
        assert!(test.is_recording_screen());
        test
    }

    pub(super) fn stop_without_clicks(&self, cx: &mut TestAppContext) {
        self.recorder().update(cx, |recorder, cx| recorder.stop(cx));
        self.main.run_until_parked();
    }

    fn started(cx: &mut TestAppContext) -> Self {
        let mut test = Self::ready(cx);
        test.click("start");
        test
    }

    pub(super) fn click(&mut self, selector: &'static str) {
        click(&mut self.main, selector);
    }

    fn is_recording_screen(&self) -> bool {
        self.workspace.read_with(&self.main, |workspace, _| {
            matches!(workspace.screen, Screen::Recording(_))
        })
    }

    fn panel(&self) -> Option<VisualTestContext> {
        let main = self.main.window_handle();
        let panel = self.main.windows().into_iter().find(|w| *w != main)?;
        Some(VisualTestContext::from_window(panel, &self.main))
    }

    pub(super) fn status(&self) -> Status {
        self.workspace.read_with(&self.main, |workspace, cx| {
            let Screen::Recording(screen) = &workspace.screen else {
                panic!("not recording");
            };
            screen.read(cx).recorder().read(cx).status().clone()
        })
    }

    pub(super) fn wait(&self, ms: u64) {
        self.main
            .executor()
            .advance_clock(Duration::from_millis(ms));
        self.main.run_until_parked();
    }

    /// Changes what the guard finds, and gives the panel time to show it.
    pub(super) fn surround(&self, surroundings: Surroundings) {
        self.mac.state().surroundings = surroundings;
        self.wait(500);
    }

    pub(super) fn recorder(&self) -> Entity<Recorder> {
        self.workspace.read_with(&self.main, |workspace, cx| {
            let Screen::Recording(screen) = &workspace.screen else {
                panic!("not recording");
            };
            screen.read(cx).recorder().clone()
        })
    }

    /// A risk comes and goes before the panel is drawn again.
    fn suspend_unseen(&self) {
        self.recorder().read_with(&self.main, |recorder, cx| {
            let now = cx.background_executor().now();
            let secure = Surroundings {
                focus: Focus::Secure,
                ..Surroundings::SAFE
            };
            assert!(recorder.live().check(secure, now));
            assert!(!recorder.live().check(Surroundings::SAFE, now));
        });
        assert_eq!(self.status().state, SessionState::Recording);
    }

    fn explanation(&self) -> String {
        self.workspace.read_with(&self.main, |workspace, cx| {
            let Screen::Recording(screen) = &workspace.screen else {
                panic!("not recording");
            };
            let explanation = screen.read(cx).recorder().read(cx).explanation();
            explanation.unwrap_or_default().to_string()
        })
    }

    pub(super) fn session(&self) -> Session {
        self.store.open(self.id).unwrap()
    }

    pub(super) fn dir(&self) -> PathBuf {
        self.root.path().join(self.id.to_string())
    }
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not on screen"));
    cx.simulate_click(bounds.center(), Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn the_panel_pauses_resumes_and_stops_the_recording(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    assert!(test.is_recording_screen());
    assert!(test.mac.outlines().is_empty());
    let mut panel = test.panel().expect("the panel is open");

    test.wait(2000);
    let status = test.status();
    assert_eq!(status.state, SessionState::Recording);
    assert_eq!((status.elapsed_ms, status.active_ms), (2000, 2000));

    click(&mut panel, "pause");
    assert_eq!(
        test.status().state,
        SessionState::Paused(PauseReason::Manual)
    );
    test.wait(3000);
    let status = test.status();
    assert_eq!((status.elapsed_ms, status.active_ms), (5000, 2000));

    click(&mut panel, "resume");
    test.wait(1000);
    let status = test.status();
    assert_eq!((status.elapsed_ms, status.active_ms), (6000, 3000));
    assert_eq!(status.steps, 0);

    click(&mut panel, "stop");
    assert!(test.panel().is_none());
    assert!(!test.is_recording_screen());
    let session = test.session();
    assert_eq!(session.summary.state, SessionState::Review);
    assert_eq!(
        session.journal.gaps(),
        [Gap {
            start_ms: 2000,
            end_ms: Some(5000),
            reason: PauseReason::Manual,
        }]
    );
    // The app carries on as usual.
    test.click("back");
    test.click("open-0");
}

#[gpui::test]
fn the_main_window_has_the_same_controls_and_stays_on_the_recording(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.click("pause");
    assert_eq!(
        test.status().state,
        SessionState::Paused(PauseReason::Manual)
    );
    test.main.simulate_keystrokes("escape cmd-n cmd-[");
    assert!(test.is_recording_screen());
    test.click("stop");
    assert!(test.panel().is_none());
    assert_eq!(test.session().summary.state, SessionState::Review);
}

#[gpui::test]
fn closing_the_panel_stops_and_saves(cx: &mut TestAppContext) {
    let test = Test::started(cx);
    let mut panel = test.panel().unwrap();
    assert!(panel.simulate_close());
    test.main.run_until_parked();
    assert!(!test.is_recording_screen());
    assert_eq!(test.session().summary.state, SessionState::Review);
}

#[gpui::test]
fn quitting_stops_and_saves_before_the_app_ends(cx: &mut TestAppContext) {
    for paused in [false, true] {
        let mut cx = cx.new_app();
        let mut test = Test::started(&mut cx);
        if paused {
            test.click("pause");
        }
        cx.quit();
        let session = test.session();
        assert_eq!(session.summary.state, SessionState::Review);
        assert_eq!(session.summary.interruption, None);
        assert_eq!(session.journal.gaps().len(), usize::from(paused));
    }
}

#[gpui::test]
fn a_failed_save_stops_the_recording_and_says_so(cx: &mut TestAppContext) {
    let test = Test::started(cx);
    let mut panel = test.panel().unwrap();
    let set_mode = |mode| {
        fs::set_permissions(test.dir(), fs::Permissions::from_mode(mode)).unwrap();
    };
    set_mode(0o500);
    click(&mut panel, "pause");
    set_mode(0o700);

    assert!(!test.is_recording_screen());
    let session = test.session();
    assert_eq!(session.summary.state, SessionState::Interrupted);
    assert_eq!(session.journal.gaps().len(), 1);
    // The folder refused the cause too, so the main window has to give it.
    assert_eq!(
        session.summary.interruption,
        Some(Interruption::UnexpectedExit)
    );
    let problem = test
        .workspace
        .read_with(&test.main, |workspace, _| workspace.problem.clone());
    assert!(problem.unwrap().contains("Could not save the session"));
    // The user may be looking at another app, so the panel stays and explains it too.
    assert!(panel.debug_bounds("pause").is_none());
    assert!(panel.debug_bounds("resume").is_none());
    click(&mut panel, "close");
    assert!(test.panel().is_none());
}

#[gpui::test]
fn being_in_another_window_suspends_until_the_user_returns(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    let mut panel = test.panel().unwrap();
    test.wait(1000);
    for active in [WindowOwnership::Unselected, WindowOwnership::Unknown] {
        test.surround(Surroundings {
            active,
            ..Surroundings::SAFE
        });
        let SessionState::Paused(PauseReason::Suspended(reason)) = test.status().state else {
            panic!("{:?}", test.status());
        };
        assert!(reason.resumes_by_itself());
        assert_eq!(ui::state_label(test.status().state), "Suspended");
        assert_eq!(test.explanation(), ui::suspend_reason(reason));
        test.surround(Surroundings::SAFE);
        assert_eq!(test.status().state, SessionState::Recording);
        assert_eq!(test.explanation(), "");
    }

    // Pausing while away means that returning does not resume.
    test.surround(Surroundings {
        active: WindowOwnership::Unselected,
        ..Surroundings::SAFE
    });
    click(&mut panel, "pause");
    test.surround(Surroundings::SAFE);
    assert_eq!(
        test.status().state,
        SessionState::Paused(PauseReason::Manual)
    );
    click(&mut panel, "resume");
    assert_eq!(test.status().state, SessionState::Recording);

    test.click("stop");
    let reasons: Vec<_> = test
        .session()
        .journal
        .gaps()
        .iter()
        .map(|gap| gap.reason)
        .collect();
    let outside = PauseReason::Suspended(SuspendReason::OutsideScope);
    let unknown = PauseReason::Suspended(SuspendReason::UnknownWindow);
    assert_eq!(reasons, [outside, unknown, outside, PauseReason::Manual]);
}

#[gpui::test]
fn after_a_safety_risk_only_the_user_resumes_and_only_once_it_is_over(cx: &mut TestAppContext) {
    let safe = Surroundings::SAFE;
    for (surroundings, reason) in [
        (
            Surroundings {
                has_permissions: false,
                ..safe
            },
            SuspendReason::PermissionLost,
        ),
        (
            Surroundings {
                window_exists: false,
                ..safe
            },
            SuspendReason::WindowClosed,
        ),
        (
            Surroundings {
                focus: Focus::Secure,
                ..safe
            },
            SuspendReason::SecureField,
        ),
        (
            Surroundings {
                secure_input: true,
                ..safe
            },
            SuspendReason::SecureInput,
        ),
        (
            Surroundings {
                focus: Focus::Unknown,
                ..safe
            },
            SuspendReason::PolicyUnavailable,
        ),
    ] {
        let mut cx = cx.new_app();
        let test = Test::started(&mut cx);
        let mut panel = test.panel().unwrap();
        let suspended = SessionState::Paused(PauseReason::Suspended(reason));
        test.surround(surroundings);
        assert_eq!(test.status().state, suspended);
        assert_eq!(test.explanation(), ui::suspend_reason(reason));

        click(&mut panel, "resume");
        assert_eq!(test.status().state, suspended);
        let refusal = format!("Can't resume yet. {}", ui::suspend_reason(reason));
        assert_eq!(test.explanation(), refusal);

        test.surround(safe);
        assert_eq!(test.status().state, suspended);
        assert_eq!(test.explanation(), ui::suspend_reason(reason));
        click(&mut panel, "resume");
        assert_eq!(test.status().state, SessionState::Recording);
        // Leaves the app without a recording.
        click(&mut panel, "stop");
        assert_eq!(test.session().journal.gaps().len(), 1);
    }
}

#[gpui::test]
fn pressing_pause_never_resumes(cx: &mut TestAppContext) {
    let reason = SuspendReason::SecureField;
    let suspended = SessionState::Paused(PauseReason::Suspended(reason));

    let mut whole = cx.new_app();
    let test = Test::started(&mut whole);
    let mut panel = test.panel().unwrap();
    test.wait(500);
    test.suspend_unseen();
    click(&mut panel, "pause");
    assert_eq!(test.status().state, suspended);
    test.wait(500);
    assert_eq!(test.status().state, suspended);
    click(&mut panel, "stop");

    // The button changes to Resume in the middle of the click.
    let mut split = cx.new_app();
    let test = Test::started(&mut split);
    let mut panel = test.panel().unwrap();
    test.wait(500);
    let pause = panel.debug_bounds("pause").unwrap().center();
    panel.simulate_mouse_down(pause, MouseButton::Left, Modifiers::default());
    test.suspend_unseen();
    test.wait(500);
    let resume = panel.debug_bounds("resume").unwrap();
    panel.simulate_mouse_up(resume.center(), MouseButton::Left, Modifiers::default());
    panel.run_until_parked();
    assert_eq!(test.status().state, suspended);
    click(&mut panel, "resume");
    assert_eq!(test.status().state, SessionState::Recording);
    click(&mut panel, "stop");
}

#[gpui::test]
fn the_keyboard_focus_stays_when_pause_becomes_resume(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    press("enter", &mut test.main);
    let paused = SessionState::Paused(PauseReason::Manual);
    assert_eq!(test.status().state, paused);
    press("enter", &mut test.main);
    assert_eq!(test.status().state, SessionState::Recording);
}

#[gpui::test]
fn recording_suspends_when_the_guard_is_stuck(cx: &mut TestAppContext) {
    let test = Test::started(cx);
    let recorder = test.recorder();
    recorder.update(&mut test.main.clone(), |recorder, _| recorder.stop_guard());
    test.wait(1500);
    let reason = PauseReason::Suspended(SuspendReason::PolicyUnavailable);
    assert_eq!(test.status().state, SessionState::Paused(reason));
}

#[gpui::test]
fn start_checks_again_that_everything_is_in_place(cx: &mut TestAppContext) {
    let mut test = Test::ready(cx);
    // Since the last refresh.
    test.mac.state().granted.pop();
    test.click("start");
    assert!(!test.is_recording_screen());
    assert!(test.panel().is_none());
    assert_eq!(test.session().summary.state, SessionState::Draft);
    assert!(test.main.debug_bounds("start").is_none());
}

/// Renders the panel in each state. Set `DEMONSTRAL_RENDER_DIR`
/// to keep the images.
#[test]
#[ignore = "needs a Metal GPU, which CI runners may not provide"]
fn renders_the_panel_in_light_and_dark() {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(BrandAssets),
        gpui_platform::current_headless_renderer,
    );
    cx.update(|cx| cx.text_system().add_fonts(fonts()).unwrap());
    let scope = window(
        1,
        "com.apple.Notes",
        "Notes",
        "A note with a title that is far too long to fit on one line of the panel",
    );
    for state in [
        "recording",
        "paused",
        "suspended",
        "offer",
        "refused",
        "no-shortcut",
        "failed",
    ] {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = store.create("Book a slot", "").unwrap();
        store.transition(id, SessionAction::MakeReady).unwrap();
        let recording = store.start_recording(id).unwrap();
        let now = cx.update(|cx| cx.background_executor().now());
        let live = Arc::new(LiveRecording::new(
            recording,
            now - Duration::from_secs(4000),
        ));
        let mut surroundings = Surroundings::SAFE;
        match state {
            // Those with the longest explanations.
            "suspended" | "no-shortcut" => surroundings.active = WindowOwnership::Unknown,
            "offer" => surroundings.active = WindowOwnership::Unselected,
            "refused" => surroundings.secure_input = true,
            _ => {}
        }
        live.check(surroundings, now);
        if ["paused", "failed"].contains(&state) {
            live.pause(now - Duration::from_secs(60)).unwrap();
        }
        if state == "failed" {
            let dir = root.path().join(id.to_string());
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
            live.save();
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let recorder = cx.update(|cx| {
            cx.set_global(CurrentAppearance(WindowAppearance::Light));
            let mac = Arc::new(FakeMac::default());
            mac.state().surroundings = surroundings;
            mac.state().is_shortcut_taken = state == "no-shortcut";
            mac.state().unselected = (state == "offer").then_some(2);
            let services = services(root.path(), mac);
            let windows = vec![scope.clone()];
            let recorder =
                cx.new(|cx| Recorder::new(id, "Book a slot".into(), windows, live, services, cx));
            if state == "refused" {
                recorder.update(cx, |recorder, cx| recorder.resume(cx));
            }
            recorder
        });
        let panel = cx
            .open_window(Panel::size(), |window, cx| {
                cx.new(|cx| Panel::new(recorder, window, cx))
            })
            .unwrap();
        cx.run_until_parked();
        // The panel shows an offer when it next refreshes.
        cx.advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
        for (suffix, appearance) in [
            ("light", WindowAppearance::Light),
            ("dark", WindowAppearance::Dark),
        ] {
            cx.update_window(panel.into(), |_, window, cx| {
                cx.set_global(CurrentAppearance(appearance));
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            let image = cx.capture_screenshot(panel.into()).unwrap();
            assert!(image.width() > 0);
            if let Some(dir) = std::env::var_os("DEMONSTRAL_RENDER_DIR") {
                let file = format!("panel-{state}-{suffix}.png");
                image.save(PathBuf::from(dir).join(file)).unwrap();
            }
        }
    }
}

fn approve() -> Found {
    Found::Inside {
        window: 1,
        title: Some("Shopping".into()),
        target: Target::Accessibility {
            role: "AXButton".into(),
            label: Some(Label {
                text: "Approve".into(),
                source: Some(LabelSource::Title),
            }),
            bounds: Some(Bounds {
                x: 20.,
                y: 40.,
                width: 80.,
                height: 30.,
            }),
        },
        place: Place {
            window: WINDOW,
            began_in: WINDOW,
        },
    }
}

const WINDOW: ScreenArea = ScreenArea {
    origin: ScreenPoint { x: 1., y: 50. },
    width: 400.,
    height: 300.,
};

impl Test {
    pub(super) fn now(&self) -> std::time::Instant {
        self.main.executor().now()
    }

    /// Clicks in the chosen window. Returns whether anyone looked at what was clicked.
    pub(super) fn press(&self, found: Found) -> bool {
        let was_seen = self.mac.click(self.now(), found);
        self.main.run_until_parked();
        was_seen
    }

    /// Presses a button at 30, 50 in the chosen window, without releasing it.
    fn down(&self, at: std::time::Instant, button: Button, look: &mut dyn FnMut() -> Found) {
        self.mac.input(Input::Down {
            at,
            point: ScreenPoint { x: 31., y: 100. },
            button,
            is_second: false,
            look,
        });
    }

    fn up(&self, pressed_at: std::time::Instant) {
        self.mac.input(Input::Up {
            pressed_at,
            at: self.now(),
            open_until: self.now() + Duration::from_millis(500),
        });
        self.main.run_until_parked();
    }

    /// Moves the pointer to a place in the chosen window.
    fn drag_to(&self, pressed_at: std::time::Instant, x: f64, y: f64) {
        self.mac.input(Input::Dragged {
            pressed_at,
            at: self.now(),
            point: ScreenPoint {
                x: WINDOW.origin.x + x,
                y: WINDOW.origin.y + y,
            },
        });
        self.main.run_until_parked();
    }

    /// Scrolls 100 points down. Returns whether anyone looked at what was scrolled.
    fn scroll(&self, is_new: bool, found: Found) -> bool {
        let mut was_seen = false;
        let now = self.now();
        self.mac.input(Input::Scrolled {
            from: now,
            until: now,
            extent: Extent::new(0., 100.),
            is_new,
            look: &mut || {
                was_seen = true;
                found.clone()
            },
        });
        self.main.run_until_parked();
        was_seen
    }

    fn actions(&self) -> Vec<Action> {
        let events = self.session().journal.events.into_iter();
        events.map(|event| event.action).collect()
    }

    /// Where clicks may be missing.
    fn marked(&self) -> Vec<(u64, u64, IncompleteCause)> {
        let incomplete = self.session().journal.incomplete.into_iter();
        incomplete
            .map(|part| (part.start_ms, part.end_ms, part.cause))
            .collect()
    }

    fn clicks(&self) -> Vec<(u64, Interaction)> {
        let events = self.session().journal.events.into_iter();
        events
            .filter_map(|event| match event.action {
                Action::Click(click) => Some((event.at_ms, *click)),
                Action::WindowChange(_) => None,
                other => panic!("{other:?}"),
            })
            .collect()
    }
}

#[gpui::test]
fn a_click_becomes_one_saved_step(cx: &mut TestAppContext) {
    let mut test = Test::ready(cx);
    assert!(!test.mac.is_observing(), "only recording observes");
    test.click("start");
    assert!(test.mac.is_observing());
    test.wait(1200);
    assert!(test.press(approve()));
    test.wait(800);
    assert_eq!(test.status().steps, 0, "it still waits for its image");
    test.wait(800);
    assert_eq!(test.status().steps, 1);
    test.click("stop");
    assert!(!test.mac.is_observing());

    let session = test.session();
    let [event] = &session.journal.events[..] else {
        panic!("{:?}", session.journal.events);
    };
    assert_eq!(
        (event.id.to_string().as_str(), event.at_ms),
        ("event-001", 1200)
    );
    let Found::Inside { title, target, .. } = approve() else {
        unreachable!()
    };
    let image = |taken_ms| {
        Image::Captured(Screenshot {
            asset: AssetId(1),
            scope: Scope::Window(1),
            taken_from_ms: taken_ms,
            taken_until_ms: taken_ms,
            width: 4,
            height: 2,
            mapping: Mapping {
                origin: ScreenPoint { x: 1., y: 50. },
                scale: 2.,
            },
            window: Some(ScreenPoint { x: 1., y: 50. }),
        })
    };
    let expected = Interaction {
        window: WindowContext {
            app: Some("Notes".into()),
            title,
            number: 1,
        },
        target,
        before: image(1000),
        after: image(2000),
    };
    assert_eq!(event.action, Action::Click(Box::new(expected)));
    // The window did not change, so one file is enough.
    assert_eq!(session.journal.assets.len(), 1);
    let [step] = session.workflow.steps() else {
        panic!("{:?}", session.workflow);
    };
    assert_eq!(step.authored().instruction, "Click “Approve” (button)");
    assert_eq!(step.source_events, [event.id]);
    assert!(test.main.debug_bounds("step-0").is_some(), "it is listed");
}

#[gpui::test]
fn clicks_that_may_not_be_observed_are_not_even_looked_at(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.wait(100);
    test.press(approve());
    test.click("pause");
    test.wait(100);
    let while_paused = test.now();
    assert!(!test.press(approve()));
    test.click("resume");
    test.wait(100);
    // Delivered late.
    assert!(!test.mac.click(while_paused, approve()));
    test.surround(Surroundings {
        active: WindowOwnership::Unselected,
        ..Surroundings::SAFE
    });
    assert!(!test.press(approve()));
    test.surround(Surroundings::SAFE);
    // Such as on the recorder panel.
    assert!(test.press(Found::Elsewhere));
    test.click("stop");
    assert!(!test.press(approve()));
    assert_eq!(test.clicks().len(), 1);
    assert!(test.session().journal.incomplete.is_empty());
}

#[gpui::test]
fn a_target_found_after_a_pause_is_discarded(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.wait(100);
    let recorder = test.recorder();
    let live = recorder.read_with(&test.main, |recorder, _| recorder.shared_live());
    // The pause comes during the lookup, and is over before the button is released.
    let pressed_at = test.now();
    test.down(pressed_at, Button::Main, &mut || {
        live.pause(test.now()).unwrap();
        approve()
    });
    live.resume(test.now()).unwrap();
    test.wait(100);
    test.up(pressed_at);
    test.wait(500);
    assert_eq!(test.status().steps, 0);
    test.click("stop");
    assert!(test.clicks().is_empty());
    // That there was a click is all that is kept.
    assert_eq!(test.marked(), [(100, 100, IncompleteCause::NotInTime)]);
}

#[gpui::test]
fn a_click_in_a_secure_field_suspends_at_once_and_leaves_only_a_gap(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.wait(100);
    test.press(Found::Unsafe(Surroundings {
        focus: Focus::Secure,
        ..Surroundings::SAFE
    }));
    let reason = PauseReason::Suspended(SuspendReason::SecureField);
    test.wait(250);
    assert_eq!(test.status().state, SessionState::Paused(reason));
    test.click("stop");
    let journal = test.session().journal;
    assert!(journal.events.is_empty() && journal.incomplete.is_empty());
    let gaps = journal.gaps();
    assert_eq!((gaps.len(), gaps[0].reason), (1, reason));
}

#[gpui::test]
fn what_was_missed_is_marked_and_nothing_takes_its_place(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.wait(1000);
    test.press(Found::Unchecked);
    // A press whose release was dropped, followed by the release of another.
    let from = test.now();
    test.down(from, Button::Main, &mut approve);
    test.wait(500);
    let until = test.now();
    let cause = IncompleteCause::QueueFull;
    test.mac.input(Input::Missed(Missed { from, until, cause }));
    test.up(until);
    test.click("stop");
    let session = test.session();
    assert!(session.journal.events.is_empty());
    assert_eq!(
        test.marked(),
        [
            (1000, 1000, IncompleteCause::CheckFailed),
            (1000, 1500, IncompleteCause::QueueFull),
        ]
    );
}

#[gpui::test]
fn a_click_whose_release_was_queued_survives_an_overflow_after_it(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.wait(1000);
    let pressed_at = test.now();
    test.down(pressed_at, Button::Main, &mut approve);
    test.wait(500);
    // Reported before the release, although it happened later.
    test.mac.input(Input::Missed(Missed {
        from: test.now(),
        until: test.now(),
        cause: IncompleteCause::QueueFull,
    }));
    test.up(pressed_at);
    test.click("stop");
    assert_eq!(test.clicks().len(), 1);
    assert_eq!(test.marked(), [(1500, 1500, IncompleteCause::QueueFull)]);
}

#[gpui::test]
fn a_click_still_waiting_when_recording_suspends_is_marked(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.wait(1000);
    let waiting = test.now();
    test.wait(10);
    let away = Surroundings {
        active: WindowOwnership::Unselected,
        ..Surroundings::SAFE
    };
    test.surround(away);
    assert!(!test.mac.click(waiting, approve()));
    // Made during the suspension.
    assert!(!test.press(approve()));
    // Recording may even have resumed before the next one is reached.
    test.surround(Surroundings::SAFE);
    assert!(!test.mac.click(waiting, approve()));
    test.click("stop");
    assert!(test.clicks().is_empty());
    let marked = test.marked();
    assert!(!marked.is_empty());
    for part in marked {
        assert_eq!(part, (1000, 1000, IncompleteCause::NotInTime));
    }
}

#[gpui::test]
fn clicks_still_waiting_at_the_end_are_marked(cx: &mut TestAppContext) {
    for quits in [false, true] {
        let mut cx = cx.new_app();
        let mut test = Test::started(&mut cx);
        test.wait(1000);
        let from = test.now();
        test.wait(200);
        test.mac.state().unfinished = vec![Missed {
            from,
            until: test.now(),
            cause: IncompleteCause::NotInTime,
        }];
        if quits {
            cx.quit();
        } else {
            test.click("stop");
        }
        assert!(test.clicks().is_empty());
        assert_eq!(test.marked(), [(1000, 1200, IncompleteCause::NotInTime)]);
        assert_eq!(test.session().summary.state, SessionState::Review);
    }
}

impl Test {
    fn shots(&self) -> usize {
        self.mac.state().shots
    }

    fn assets(&self) -> usize {
        fs::read_dir(self.dir().join("assets")).unwrap().count()
    }
}

#[gpui::test]
fn screenshots_are_taken_twice_a_second_and_only_while_recording(cx: &mut TestAppContext) {
    let mut test = Test::ready(cx);
    test.wait(2000);
    assert_eq!(test.shots(), 0, "not during setup");
    test.click("start");
    // Different every time, so that none could be left out for being the same.
    test.mac.state().is_moving = true;
    let before = test.shots();
    test.wait(20_000);
    let taken = test.shots() - before;
    assert!((36..=41).contains(&taken), "{taken}");
    assert_eq!(test.assets(), 0, "nothing was done");

    test.click("pause");
    let paused = test.shots();
    test.wait(3000);
    test.click("resume");
    test.surround(Surroundings {
        active: WindowOwnership::Unselected,
        ..Surroundings::SAFE
    });
    let suspended = test.shots();
    assert!(suspended <= paused + 1);
    test.wait(3000);
    assert_eq!(test.shots(), suspended);
    test.click("stop");
    test.wait(3000);
    assert_eq!(test.shots(), suspended);
    assert_eq!(test.assets(), 0);
}

#[gpui::test]
fn a_window_that_keeps_changing_is_labelled(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.mac.state().is_moving = true;
    test.wait(1200);
    test.press(approve());
    test.wait(2500);
    // The next click comes before anything could be seen of this one.
    test.press(approve());
    test.wait(200);
    test.press(approve());
    test.click("stop");
    let clicks = test.clicks();
    let after: Vec<_> = clicks.iter().map(|(_, click)| click.after).collect();
    let Image::DidNotSettle(screenshot) = after[0] else {
        panic!("{after:?}");
    };
    assert!((1201..=3200).contains(&screenshot.taken_from_ms));
    assert_eq!(after[1], Image::Unavailable(NoImage::NextInteraction));
    assert_eq!(after[2], Image::Unavailable(NoImage::Stopped));
    for (at_ms, click) in clicks {
        let Image::Captured(before) = click.before else {
            panic!("{click:?}");
        };
        assert!(before.taken_until_ms < at_ms && at_ms - before.taken_from_ms <= 1000);
    }
}

#[gpui::test]
fn a_click_waiting_to_be_reported_holds_back_the_one_before_it(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.wait(1200);
    test.press(approve());
    test.wait(100);
    // Made before any screenshot of the result, but reported only much later.
    let waiting = test.now();
    test.mac.state().unfinished = vec![Missed {
        from: waiting,
        until: waiting,
        cause: IncompleteCause::NotInTime,
    }];
    test.wait(4000);
    assert_eq!(test.status().steps, 0);
    test.mac.state().unfinished.clear();
    test.mac.click(waiting, approve());
    test.wait(500);
    test.click("stop");
    let clicks = test.clicks();
    assert_eq!(clicks.len(), 2);
    assert_eq!(
        clicks[0].1.after,
        Image::Unavailable(NoImage::NextInteraction)
    );
}

#[gpui::test]
fn what_is_shown_during_a_break_never_reaches_the_disk(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.wait(1200);
    test.press(approve());
    // The pause comes while a screenshot is being taken, which then shows a secret.
    let recorder = test.recorder();
    let live = recorder.read_with(&test.main, |recorder, _| recorder.shared_live());
    let executor = test.main.executor().clone();
    test.mac.state().shows = 200;
    test.mac.state().during_shot = Some(Box::new(move || live.pause(executor.now()).unwrap()));
    test.wait(1000);
    assert_eq!(
        test.status().state,
        SessionState::Paused(PauseReason::Manual)
    );
    test.mac.state().shows = 1;
    test.click("resume");
    test.wait(100);
    test.press(approve());
    test.wait(2500);
    test.click("stop");
    let clicks = test.clicks();
    assert_eq!(clicks.len(), 2);
    assert_eq!(clicks[0].1.after, Image::Unavailable(NoImage::Paused));
    // Everything saved shows the same as before the secret, so it is a single file.
    assert_eq!(test.assets(), 1);
}

#[gpui::test]
fn a_screenshot_is_dropped_if_the_window_turns_out_to_be_unsafe(cx: &mut TestAppContext) {
    let secure = Surroundings {
        focus: Focus::Secure,
        ..Surroundings::SAFE
    };
    for (no_shot, reason) in [
        (None, SuspendReason::SecureField),
        // The permission check says otherwise, but macOS knows better.
        (Some(NoShot::Refused), SuspendReason::PermissionLost),
    ] {
        let mut cx = cx.new_app();
        let mut test = Test::started(&mut cx);
        // Only the check after the screenshot can notice.
        let recorder = test.recorder();
        recorder.update(&mut test.main.clone(), |recorder, _| recorder.stop_guard());
        test.wait(200);
        if no_shot.is_none() {
            test.mac.state().surroundings = secure;
        }
        test.mac.state().no_shot = no_shot;
        test.wait(600);
        let suspended = SessionState::Paused(PauseReason::Suspended(reason));
        assert_eq!(test.status().state, suspended);
        test.click("stop");
        assert_eq!(test.assets(), 0);
    }
}

#[gpui::test]
fn a_click_without_screenshots_says_why(cx: &mut TestAppContext) {
    let mut test = Test::ready(cx);
    test.mac.state().no_shot = Some(NoShot::SystemTooOld);
    test.click("start");
    test.wait(1200);
    test.press(approve());
    test.wait(3000);
    test.click("stop");
    let (_, click) = &test.clicks()[0];
    let none = Image::Unavailable(NoImage::SystemTooOld);
    assert_eq!((click.before, click.after), (none, none));
}

#[gpui::test]
fn quitting_waits_until_the_last_click_and_its_image_are_saved(cx: &mut TestAppContext) {
    let mut cx = cx.new_app();
    let test = Test::started(&mut cx);
    test.wait(1200);
    test.press(approve());
    assert_eq!(test.status().steps, 0, "it still waits for its image");
    cx.quit();
    let session = test.session();
    assert_eq!(session.summary.state, SessionState::Review);
    assert!(session.missing_assets.is_empty());
    let clicks = test.clicks();
    assert_eq!(clicks.len(), 1);
    assert!(matches!(clicks[0].1.before, Image::Captured(_)));
    assert_eq!(clicks[0].1.after, Image::Unavailable(NoImage::Stopped));
    assert_eq!(test.assets(), 1);
}

fn at_control(role: &str, label: Option<&str>, at: std::time::Instant) -> Focused {
    Focused::Moved {
        at,
        window: 1,
        is_arrival: false,
        title: Some("Shopping".into()),
        target: Target::Accessibility {
            role: role.into(),
            label: label.map(|text| Label {
                text: text.into(),
                source: Some(LabelSource::Description),
            }),
            bounds: None,
        },
        is_text_entry: role == "AXTextField",
    }
}

impl Test {
    /// The focus moves, and is looked at.
    fn focus(&self, role: &str, label: Option<&str>) {
        let focused = at_control(role, label, self.now());
        self.mac.state().focused = focused;
        self.wait(200);
    }

    /// The kind and label of every event, in order.
    fn kinds(&self) -> Vec<(&'static str, Option<String>)> {
        let events = self.session().journal.events.into_iter();
        events
            .map(|event| {
                let (kind, target) = match event.action {
                    Action::Click(click) => ("click", click.target),
                    Action::Focus(control) => ("focus", control.target),
                    Action::TextEntry(control) => ("text entry", control.target),
                    other => panic!("{other:?}"),
                };
                let Target::Accessibility { label, .. } = target else {
                    panic!("{target:?}");
                };
                (kind, label.map(|label| label.text))
            })
            .collect()
    }
}

fn kind(kind: &'static str, label: &str) -> (&'static str, Option<String>) {
    (kind, Some(label.into()))
}

#[gpui::test]
fn each_visit_to_a_field_leaves_one_placeholder(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.focus("AXTextField", Some("Note"));
    // Typing for a while.
    test.wait(3000);
    test.focus("AXTextField", None);
    test.focus("AXButton", Some("Approve"));
    test.click("stop");
    let expected = [
        kind("text entry", "Note"),
        ("text entry", None),
        kind("focus", "Approve"),
    ];
    assert_eq!(test.kinds(), expected);
    let workflow = test.session().workflow;
    let needs: Vec<_> = workflow.needing_input().map(|step| step.id).collect();
    let steps = workflow.steps();
    assert_eq!(needs, [steps[0].id, steps[1].id]);
    assert_eq!(steps[0].authored().instruction, "");
    let instruction = &steps[2].authored().instruction;
    assert_eq!(instruction, "Move the focus to “Approve” (button)");
}

#[gpui::test]
fn clicking_into_a_field_leaves_the_click_and_one_placeholder(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.wait(1200);
    test.press(approve());
    test.focus("AXTextField", Some("Note"));
    test.wait(2500);
    // Again, in the same field.
    test.press(approve());
    test.wait(2500);
    // A click that moves the focus to what was clicked says so already.
    test.press(approve());
    test.focus("AXButton", Some("Approve"));
    test.wait(2500);
    test.click("stop");
    let click = kind("click", "Approve");
    let entry = kind("text entry", "Note");
    assert_eq!(test.kinds(), [click.clone(), entry, click.clone(), click]);
    let Action::Click(first) = &test.session().journal.events[0].action else {
        unreachable!()
    };
    assert!(matches!(first.after, Image::Captured(_)), "{first:?}");
}

#[gpui::test]
fn the_focus_at_the_start_counts_only_where_text_is_entered(cx: &mut TestAppContext) {
    for (role, count) in [("AXButton", 0), ("AXTextField", 1)] {
        let mut cx = cx.new_app();
        let mut test = Test::ready(&mut cx);
        test.wait(500);
        assert_eq!(test.mac.state().looks, 0, "only recording looks");
        let focused = at_control(role, Some("Note"), test.now());
        test.mac.state().focused = focused;
        test.click("start");
        test.wait(500);
        test.click("stop");
        assert_eq!(test.kinds().len(), count, "{role}");
    }
}

#[gpui::test]
fn the_focus_is_not_looked_at_during_a_pause(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.wait(300);
    test.click("pause");
    let looks = test.mac.state().looks;
    assert!(looks > 0);
    test.focus("AXTextField", Some("synthetic-secret-4929"));
    test.focus("AXTextField", Some("Note"));
    test.wait(1000);
    assert_eq!(test.mac.state().looks, looks);
    test.click("resume");
    test.wait(300);
    test.click("stop");
    assert_eq!(test.kinds(), [kind("text entry", "Note")]);
}

#[gpui::test]
fn focus_in_a_secure_field_leaves_only_a_gap(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.focus("AXTextField", Some("Note"));
    let secure = Surroundings {
        focus: Focus::Secure,
        ..Surroundings::SAFE
    };
    test.mac.state().focused = Focused::Unsafe(secure);
    test.surround(secure);
    let reason = PauseReason::Suspended(SuspendReason::SecureField);
    assert_eq!(test.status().state, SessionState::Paused(reason));
    // Back in the field from before, which is another visit.
    test.focus("AXTextField", Some("Note"));
    test.surround(Surroundings::SAFE);
    assert_eq!(test.status().state, SessionState::Paused(reason));
    test.click("resume");
    test.wait(300);
    test.click("stop");
    let entry = kind("text entry", "Note");
    assert_eq!(test.kinds(), [entry.clone(), entry]);
    let journal = test.session().journal;
    let reasons: Vec<_> = journal.gaps().iter().map(|gap| gap.reason).collect();
    assert_eq!(reasons, [reason]);
    assert!(journal.incomplete.is_empty());
}

#[gpui::test]
fn all_of_the_time_in_which_text_entries_may_be_missing_is_marked(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.mac.state().focused = Focused::Unchecked;
    test.wait(500);
    test.mac.state().focused = Focused::Nowhere;
    test.wait(500);
    test.mac.state().focused = Focused::Unchecked;
    let fail = |test: &Test| {
        for _ in 0..30 {
            test.wait(100);
        }
    };
    fail(&test);
    // It still fails after a pause.
    test.click("pause");
    test.wait(1000);
    test.click("resume");
    fail(&test);
    test.click("stop");
    assert!(test.kinds().is_empty());
    let marked = test.marked();
    assert_eq!(marked.len(), 2, "{marked:?}");
    // From the first look that failed until recording broke off.
    for ((start, end, cause), (began, ended)) in
        marked.into_iter().zip([(1000, 4000), (5000, 8000)])
    {
        assert_eq!(cause, IncompleteCause::CheckFailed);
        assert!((began..=began + 100).contains(&start), "{start}");
        assert_eq!(end, ended);
    }
}

#[gpui::test]
fn each_gesture_becomes_one_step_with_its_images(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.wait(1200);
    assert!(test.press(approve()));
    test.wait(100);
    let second = test.now();
    test.mac.input(Input::Down {
        at: second,
        point: ScreenPoint { x: 31., y: 100. },
        button: Button::Main,
        is_second: true,
        look: &mut approve,
    });
    test.up(second);
    test.wait(2500);
    let right = test.now();
    test.down(right, Button::Right, &mut approve);
    test.up(right);
    test.wait(2500);
    assert!(test.scroll(true, approve()));
    for _ in 0..12 {
        test.wait(200);
        assert!(!test.scroll(false, approve()), "it is known already");
    }
    test.wait(2500);
    let pressed_at = test.now();
    test.down(pressed_at, Button::Main, &mut approve);
    for (x, y) in [(40., 50.), (90., 80.), (130., 50.)] {
        test.wait(100);
        test.drag_to(pressed_at, x, y);
    }
    test.up(pressed_at);
    test.wait(2500);
    assert_eq!(test.status().steps, 4);
    test.click("stop");

    let actions = test.actions();
    let [
        Action::DoubleClick(_),
        Action::RightClick(_),
        Action::Scroll(scroll),
        Action::Drag(drag),
    ] = &actions[..]
    else {
        panic!("{actions:?}");
    };
    let start = test.session().journal.events[2].at_ms;
    assert_eq!(scroll.end_ms - start, 2400);
    assert_eq!(scroll.extent, Extent::new(0., 1300.));
    let path: Vec<_> = drag.path.iter().map(|at| (at.x, at.y)).collect();
    assert_eq!(path, [(30., 50.), (40., 50.), (90., 80.), (130., 50.)]);
    for action in &actions {
        assert_eq!(action.cut_short(), None);
        let on = action.interaction().unwrap();
        assert!(matches!(on.before, Image::Captured(_)), "{on:?}");
        assert!(matches!(on.after, Image::Captured(_)), "{on:?}");
    }
    assert!(test.marked().is_empty());
    let session = test.session();
    let instructions: Vec<_> = session
        .workflow
        .steps()
        .iter()
        .map(|step| step.authored().instruction.clone())
        .collect();
    let expected = [
        "Double-click “Approve” (button)",
        "Right-click “Approve” (button)",
        "Scroll 1300 points down with the pointer over “Approve” (button)",
        "Drag “Approve” (button) 100 points right",
    ];
    assert_eq!(instructions, expected);
}

#[gpui::test]
fn a_gesture_outside_the_window_or_during_a_pause_is_not_recorded(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.wait(1200);
    // Another window, such as the recorder panel.
    let pressed_at = test.now();
    test.down(pressed_at, Button::Right, &mut || Found::Elsewhere);
    test.drag_to(pressed_at, 90., 90.);
    test.up(pressed_at);
    assert!(test.scroll(true, Found::Elsewhere));
    test.wait(50);
    assert!(!test.scroll(false, approve()), "it goes on over there");
    test.click("pause");
    test.wait(100);
    assert!(!test.scroll(true, approve()));
    let pressed_at = test.now();
    test.down(pressed_at, Button::Main, &mut || panic!("nobody may look"));
    test.drag_to(pressed_at, 90., 90.);
    test.click("resume");
    test.wait(100);
    test.drag_to(pressed_at, 95., 95.);
    test.up(pressed_at);
    test.click("stop");
    assert!(test.actions().is_empty());
    assert!(test.marked().is_empty());
}

#[gpui::test]
fn scope_loss_during_a_drag_or_scroll_keeps_only_what_came_before(cx: &mut TestAppContext) {
    let away = Surroundings {
        active: WindowOwnership::Unselected,
        ..Surroundings::SAFE
    };
    let mut test = Test::started(cx);
    test.wait(1200);
    let pressed_at = test.now();
    test.down(pressed_at, Button::Main, &mut approve);
    test.wait(100);
    test.drag_to(pressed_at, 90., 50.);
    test.surround(away);
    test.drag_to(pressed_at, 222., 50.);
    test.up(pressed_at);
    test.surround(Surroundings::SAFE);

    // Checks are made every 100 ms, so the scroll is still going on when this one comes.
    test.scroll(true, approve());
    test.surround(away);
    assert!(!test.scroll(false, approve()));
    test.surround(Surroundings::SAFE);
    // It goes on after recording did, which is a scroll of its own.
    assert!(test.scroll(false, approve()));
    test.wait(3000);

    // The pointer leaves the window, and comes back.
    let pressed_at = test.now();
    test.down(pressed_at, Button::Main, &mut approve);
    for x in [60., 500., 70.] {
        test.wait(100);
        test.drag_to(pressed_at, x, 50.);
    }
    test.up(pressed_at);
    test.wait(2500);
    test.click("stop");
    let actions = test.actions();
    let cut_short: Vec<_> = actions.iter().map(Action::cut_short).collect();
    let (broke_off, left) = (Some(CutShort::BrokeOff), Some(CutShort::LeftWindow));
    assert_eq!(cut_short, [broke_off, broke_off, None, left]);
    for (index, end) in [(0, 90.), (3, 60.)] {
        let Action::Drag(drag) = &actions[index] else {
            panic!("{actions:?}");
        };
        let path: Vec<_> = drag.path.iter().map(|at| at.x).collect();
        assert_eq!(path, [30., end]);
    }
    let journal = fs::read_to_string(test.dir().join("journal.jsonl")).unwrap();
    assert!(!journal.contains("222"));
}

/// A window of another app than the first.
fn browser() -> AppWindow {
    AppWindow {
        pid: 200,
        ..window(2, "com.apple.Safari", "Safari", "Booking")
    }
}

/// Another window of the first app.
fn ideas() -> AppWindow {
    window(3, "com.apple.Notes", "Notes", "Ideas")
}

/// What `approve` finds, but in this window.
fn approve_in(clicked: &AppWindow) -> Found {
    let Found::Inside { target, place, .. } = approve() else {
        unreachable!()
    };
    Found::Inside {
        window: clicked.id,
        title: clicked.title.clone(),
        target,
        place,
    }
}

const OUTSIDE: Surroundings = Surroundings {
    active: WindowOwnership::Unselected,
    ..Surroundings::SAFE
};

const SUSPENDED: SessionState =
    SessionState::Paused(PauseReason::Suspended(SuspendReason::OutsideScope));

impl Test {
    /// Recording Notes and Safari.
    fn started_with_two(cx: &mut TestAppContext) -> Self {
        let mut test = Self::ready(cx);
        test.mac.state().windows.push(browser());
        test.wait(3000);
        test.click("window-2");
        test.click("start");
        test.wait(500);
        assert_eq!(test.mac.state().watched, [1, 2]);
        test
    }

    /// The user goes to a selected window.
    fn go_to(&self, id: u32) {
        self.mac.state().active = id;
        self.mac.state().unselected = None;
        self.surround(Surroundings::SAFE);
    }

    /// The user goes to a window that is not selected.
    fn leave_for(&self, id: u32) {
        self.mac.state().unselected = Some(id);
        self.surround(OUTSIDE);
    }

    fn shown_window(&self) -> (SharedString, SharedString) {
        let recorder = self.recorder();
        recorder.read_with(&self.main, |recorder, _| recorder.shown_window())
    }

    fn offered(&self) -> Option<u32> {
        let recorder = self.recorder();
        recorder.read_with(&self.main, |recorder, _| recorder.offered())
    }

    fn not_added(&self) -> Option<SharedString> {
        let recorder = self.recorder();
        recorder.read_with(&self.main, |recorder, _| recorder.not_added())
    }

    /// The kind and window number of every event, in order.
    fn windows_used(&self) -> Vec<(&'static str, u32)> {
        let kind = |action: &Action| match action {
            Action::Click(_) => "click",
            Action::WindowChange(_) => "window",
            Action::ScopeChange(_) => "scope",
            other => panic!("{other:?}"),
        };
        let actions = self.actions();
        let used = actions.iter();
        used.map(|action| (kind(action), action.window().unwrap().number))
            .collect()
    }

    /// Whether any file of the session contains this text.
    fn is_stored(&self, text: &str) -> bool {
        let files = fs::read_dir(self.dir()).unwrap().map(|file| file.unwrap());
        let mut files = files.filter(|file| file.file_type().unwrap().is_file());
        files.any(|file| {
            let content = fs::read(file.path()).unwrap();
            String::from_utf8_lossy(&content).contains(text)
        })
    }
}

#[gpui::test]
fn moving_between_chosen_windows_goes_on_recording(cx: &mut TestAppContext) {
    let mut test = Test::started_with_two(cx);
    assert_eq!(test.shown_window(), ("Notes".into(), "Shopping".into()));
    test.go_to(2);
    assert_eq!(test.status().state, SessionState::Recording);
    assert_eq!(test.shown_window(), ("Safari".into(), "Booking".into()));
    assert_eq!(test.status().steps, 1);
    test.wait(3000);
    assert_eq!(test.status().steps, 1, "one event for one change");
    test.go_to(1);
    assert_eq!(test.shown_window(), ("Notes".into(), "Shopping".into()));
    assert_eq!(test.status().steps, 2);
    test.click("stop");
    assert_eq!(test.windows_used(), [("window", 2), ("window", 1)]);
    let session = test.session();
    assert!(session.journal.gaps().is_empty());
    assert!(session.journal.incomplete.is_empty());
    assert_eq!(session.workflow.steps().len(), 2);
    assert_eq!(
        session.journal.events[0].action.instruction().unwrap(),
        "Switch to “Safari” (window 2 of the recording)"
    );
}

#[gpui::test]
fn an_image_from_before_is_never_of_the_window_used_earlier(cx: &mut TestAppContext) {
    let mut test = Test::started_with_two(cx);
    test.wait(1000);
    // Clicking is what brings the other window to the front, so there is no image of it yet.
    test.mac.state().active = 2;
    test.mac.state().shows = 9;
    assert!(test.press(approve_in(&browser())));
    test.wait(3000);
    // By now there is one.
    assert!(test.press(approve_in(&browser())));
    test.wait(3000);
    test.click("stop");
    let expected = [("window", 2), ("click", 2), ("click", 2)];
    assert_eq!(test.windows_used(), expected);
    let clicks = test.clicks();
    let first = &clicks[0].1;
    assert_eq!(first.before, Image::Unavailable(NoImage::NotInTime));
    for image in [first.after, clicks[1].1.before, clicks[1].1.after] {
        assert_eq!(image.screenshot().unwrap().scope, Scope::Window(2));
    }
}

#[gpui::test]
fn a_window_that_was_not_chosen_leaves_only_a_gap(cx: &mut TestAppContext) {
    let mut test = Test::started_with_two(cx);
    let secret = AppWindow {
        pid: 300,
        ..window(8, "com.example.Secret", "Secret App", "Secret Title")
    };
    test.mac.state().windows.push(secret.clone());
    test.leave_for(8);
    assert_eq!(test.status().state, SUSPENDED);
    let shots = test.shots();
    assert!(!test.press(approve_in(&secret)), "not even looked at");
    test.wait(2000);
    assert_eq!(test.shots(), shots);
    // To another of the chosen windows than the one before.
    test.go_to(2);
    assert_eq!(test.status().state, SessionState::Recording);
    test.click("stop");
    assert_eq!(test.windows_used(), [("window", 2)]);
    let gaps = test.session().journal.gaps();
    let reasons: Vec<_> = gaps.iter().map(|gap| gap.reason).collect();
    let outside = PauseReason::Suspended(SuspendReason::OutsideScope);
    assert_eq!(reasons, [outside]);
    assert!(!test.is_stored("Secret"));
}

#[gpui::test]
fn a_new_window_is_recorded_only_once_the_user_has_added_it(cx: &mut TestAppContext) {
    let mut test = Test::started_with_two(cx);
    let mut panel = test.panel().unwrap();
    assert!(panel.debug_bounds("add-window").is_none());
    test.mac.state().windows.push(ideas());
    test.leave_for(3);
    assert_eq!(test.status().state, SUSPENDED);
    assert_eq!(test.offered(), Some(3));
    let shots = test.shots();
    assert!(!test.press(approve_in(&ideas())), "not even looked at");
    test.wait(2000);
    assert_eq!(test.shots(), shots);
    assert!(!test.is_stored("Ideas"));
    assert_eq!(test.mac.state().watched, [1, 2]);

    click(&mut panel, "add-window");
    assert_eq!(test.mac.state().watched, [1, 2, 3]);
    assert_eq!(test.offered(), None);
    assert_eq!(test.status().steps, 1);
    assert_eq!(
        test.status().state,
        SUSPENDED,
        "until the user is back there"
    );
    test.go_to(3);
    assert_eq!(test.status().state, SessionState::Recording);
    assert_eq!(test.shown_window(), ("Notes".into(), "Ideas".into()));
    test.wait(1000);
    assert!(test.press(approve_in(&ideas())));
    test.wait(3000);
    test.click("stop");
    let expected = [("scope", 3), ("window", 3), ("click", 3)];
    assert_eq!(test.windows_used(), expected);
    let session = test.session();
    let events = &session.journal.events;
    let gap = session.journal.gaps()[0];
    assert!((gap.start_ms..=gap.end_ms.unwrap()).contains(&events[0].at_ms));
    assert!(events[1].at_ms >= gap.end_ms.unwrap());
    // All of them are steps to review.
    assert_eq!(session.workflow.steps().len(), 3);
    assert!(test.main.debug_bounds("step-0").is_some());
    assert!(test.main.debug_bounds("step-2").is_some());
}

#[gpui::test]
fn windows_of_excluded_and_other_apps_cannot_be_added(cx: &mut TestAppContext) {
    let mut test = Test::started_with_two(cx);
    let mut panel = test.panel().unwrap();
    let add = |test: &Test, panel: &mut VisualTestContext, added: AppWindow| {
        let id = added.id;
        test.mac.state().windows.push(added);
        test.leave_for(id);
        click(panel, "add-window");
        test.main.run_until_parked();
        assert_eq!(test.mac.state().watched, [1, 2], "{id}");
        assert_eq!(test.status().steps, 0, "{id}");
        test.not_added().unwrap().to_string()
    };
    let passwords = window(4, "com.apple.Passwords", "Passwords", "All");
    assert!(add(&test, &mut panel, passwords).contains("excluded app"));

    let stranger = AppWindow {
        pid: 300,
        ..window(5, "com.example.Other", "Other", "Other")
    };
    assert!(add(&test, &mut panel, stranger).contains("does not belong"));

    // The user blocked the app after the start.
    let blocked_apps = test.workspace.read_with(&test.main, |workspace, _| {
        workspace.services.blocked_apps.clone()
    });
    let app = BlockedApp {
        bundle_id: ideas().app.bundle_id.unwrap(),
        name: ideas().app.name,
    };
    blocked_apps.block(app).unwrap();
    assert!(add(&test, &mut panel, ideas()).contains("excluded app"));

    // It closed before it was added.
    test.leave_for(6);
    click(&mut panel, "add-window");
    assert!(test.not_added().unwrap().contains("closed"));
    assert_eq!(test.mac.state().watched, [1, 2]);
    test.go_to(1);
    assert_eq!(test.not_added(), None);
    test.click("stop");
    assert!(test.actions().is_empty());
}

#[gpui::test]
fn a_closed_window_needs_resume_although_others_remain(cx: &mut TestAppContext) {
    let mut test = Test::started_with_two(cx);
    test.surround(Surroundings {
        window_exists: false,
        ..Surroundings::SAFE
    });
    let closed = SessionState::Paused(PauseReason::Suspended(SuspendReason::WindowClosed));
    assert_eq!(test.status().state, closed);
    test.go_to(2);
    test.wait(2000);
    assert_eq!(test.status().state, closed, "not by itself");
    assert!(!test.press(approve_in(&browser())));
    test.click("resume");
    assert_eq!(test.status().state, SessionState::Recording);
    test.wait(500);
    test.click("stop");
    assert_eq!(test.windows_used(), [("window", 2)]);
}

impl Test {
    fn not_marked(&self) -> Option<SharedString> {
        let recorder = self.recorder();
        recorder.read_with(&self.main, |recorder, _| recorder.not_marked())
    }

    /// Returns whether the shortcut was heard.
    fn shortcut(&self) -> bool {
        let was_heard = press_shortcut();
        self.main.run_until_parked();
        was_heard
    }
}

#[gpui::test]
fn the_panel_marks_a_moment_with_the_window_in_use(cx: &mut TestAppContext) {
    let mut test = Test::started_with_two(cx);
    let mut panel = test.panel().unwrap();
    test.wait(1000);
    // The user goes from the window to the panel, whose own clicks are not recorded.
    let at = test.now();
    test.mac.click(at, Found::Elsewhere);
    click(&mut panel, "checkpoint-field");
    panel.simulate_input("Price {{shown}}");
    test.wait(200);
    press("enter", &mut panel);
    test.wait(500);
    assert_eq!(test.status().steps, 1);
    let at = test.now();
    test.mac.click(at, Found::Elsewhere);
    // The label has been used, so the next one has none.
    click(&mut panel, "checkpoint");
    test.wait(500);
    assert_eq!(test.status().steps, 2);
    // There is no image of the other window yet.
    test.mac.state().no_shot = Some(NoShot::SystemTooOld);
    test.go_to(2);
    click(&mut panel, "checkpoint");
    test.wait(500);
    test.click("stop");

    let session = test.session();
    let events = &session.journal.events;
    assert!(events.is_sorted_by_key(|event| event.at_ms));
    let actions = test.actions();
    let [
        Action::Checkpoint(first),
        Action::Checkpoint(second),
        Action::WindowChange(_),
        Action::Checkpoint(third),
    ] = &actions[..]
    else {
        panic!("{actions:?}");
    };
    assert_eq!(first.label.as_deref(), Some("Price {{shown}}"));
    assert_eq!(second.label, None);
    for checkpoint in [first, second] {
        let Image::Captured(image) = checkpoint.image else {
            panic!("{checkpoint:?}");
        };
        assert_eq!(image.scope, Scope::Window(1));
        assert_eq!(checkpoint.window.as_ref().unwrap().number, 1);
    }
    assert_eq!(third.window.as_ref().unwrap().number, 2);
    let none = Image::Unavailable(NoImage::SystemTooOld);
    assert_eq!(third.image, none);
    assert!(session.journal.incomplete.is_empty());
    let steps = session.workflow.steps();
    assert_eq!(steps[0].authored().instruction, r"Price \{{shown}}");
    assert_eq!(steps[1].authored().instruction, "Checkpoint");

    // Its one image is shown in review.
    test.click("step-0");
    test.main.run_until_parked();
    assert!(test.main.debug_bounds("image-after").is_some());
    assert!(test.main.debug_bounds("no-image-before").is_some());
}

#[gpui::test]
fn no_moment_can_be_marked_while_paused_or_suspended(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    let mut panel = test.panel().unwrap();
    test.wait(1000);
    click(&mut panel, "checkpoint-field");
    panel.simulate_input("Later");
    let refuse = |test: &Test, panel: &mut VisualTestContext| {
        assert!(panel.debug_bounds("checkpoint").is_none());
        click(panel, "no-checkpoint");
        click(panel, "checkpoint-field");
        press("enter", panel);
        assert!(test.not_marked().unwrap().contains("not added"));
        test.wait(500);
        assert_eq!(test.status().steps, 0);
    };
    click(&mut panel, "pause");
    refuse(&test, &mut panel);
    click(&mut panel, "resume");
    assert_eq!(test.not_marked(), None);
    test.surround(OUTSIDE);
    refuse(&test, &mut panel);
    test.surround(Surroundings::SAFE);

    // It is suspended after the button was drawn.
    test.suspend_unseen();
    click(&mut panel, "checkpoint");
    assert!(test.not_marked().is_some());
    assert!(panel.debug_bounds("checkpoint").is_none());
    click(&mut panel, "resume");
    // The label is still there.
    test.wait(1000);
    click(&mut panel, "checkpoint");
    test.wait(500);
    test.click("stop");
    let actions = test.actions();
    let [Action::Checkpoint(checkpoint)] = &actions[..] else {
        panic!("{actions:?}");
    };
    assert_eq!(checkpoint.label.as_deref(), Some("Later"));
}

#[gpui::test]
fn the_shortcut_pauses_and_resumes_like_the_buttons(cx: &mut TestAppContext) {
    let mut test = Test::ready(cx);
    assert!(!test.shortcut(), "only during a recording");
    test.click("start");
    test.wait(1200);
    assert!(test.press(approve()));
    test.wait(100);
    assert!(test.shortcut());
    let paused = SessionState::Paused(PauseReason::Manual);
    assert_eq!(test.status().state, paused);
    // Nothing is captured in the pause.
    let shots = test.shots();
    test.wait(2000);
    assert_eq!(test.shots(), shots);
    assert!(!test.press(approve()));
    assert!(test.shortcut());
    assert_eq!(test.status().state, SessionState::Recording);

    // Resuming is refused for as long as the reason applies.
    let secure = SuspendReason::SecureField;
    test.surround(Surroundings {
        focus: Focus::Secure,
        ..Surroundings::SAFE
    });
    let suspended = SessionState::Paused(PauseReason::Suspended(secure));
    assert!(test.shortcut());
    assert_eq!(test.status().state, suspended);
    let refusal = format!("Can't resume yet. {}", ui::suspend_reason(secure));
    assert_eq!(test.explanation(), refusal);
    test.surround(Surroundings::SAFE);
    assert_eq!(test.status().state, suspended);
    assert!(test.shortcut());
    assert_eq!(test.status().state, SessionState::Recording);

    // A press meant as Pause never resumes.
    test.suspend_unseen();
    assert!(test.shortcut());
    assert_eq!(test.status().state, suspended);
    test.shortcut();
    // In another window, it prevents the automatic resume.
    test.surround(OUTSIDE);
    assert!(test.shortcut());
    test.surround(Surroundings::SAFE);
    assert_eq!(test.status().state, paused);

    test.click("stop");
    assert!(!test.shortcut());
    let gaps = test.session().journal.gaps();
    let reasons: Vec<_> = gaps.iter().map(|gap| gap.reason).collect();
    let (manual, secure) = (PauseReason::Manual, PauseReason::Suspended(secure));
    let outside = PauseReason::Suspended(SuspendReason::OutsideScope);
    assert_eq!(reasons, [manual, secure, secure, outside, manual]);
    let clicks = test.clicks();
    assert_eq!(clicks.len(), 1);
    assert_eq!(clicks[0].1.after, Image::Unavailable(NoImage::Paused));
}

#[gpui::test]
fn without_the_shortcut_the_panel_says_so_and_still_works(cx: &mut TestAppContext) {
    let mut test = Test::ready(cx);
    test.mac.state().is_shortcut_taken = true;
    test.click("start");
    let mut panel = test.panel().unwrap();
    assert!(panel.debug_bounds("no-shortcut").is_some());
    assert!(test.main.debug_bounds("no-shortcut").is_some());
    assert!(!test.shortcut());
    click(&mut panel, "pause");
    let paused = SessionState::Paused(PauseReason::Manual);
    assert_eq!(test.status().state, paused);
    click(&mut panel, "resume");
    assert_eq!(test.status().state, SessionState::Recording);
    click(&mut panel, "stop");
    assert_eq!(test.session().summary.state, SessionState::Review);
}
