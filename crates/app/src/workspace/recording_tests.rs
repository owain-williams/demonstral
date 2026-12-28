//! Recording from Start to review, through the real screens and real files.

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, sync::Arc, time::Duration};

use demonstral_engine::{
    Gap, Interruption, PauseReason, SessionAction, SessionState, SuspendReason,
};
use demonstral_platform::Permission;
use demonstral_policy::{Focus, Surroundings, WindowOwnership};
use demonstral_storage::{Session, SessionId, SessionStore, Status};
use gpui::{
    HeadlessAppContext, Modifiers, MouseButton, TestAppContext, VisualTestContext,
    WindowAppearance, size,
};
use gpui_platform_apple::AppleTextSystem;

use super::{tests::press, *};
use crate::{
    assets::{BrandAssets, fonts},
    system::fake::{FakeMac, services, window},
};

struct Test {
    root: tempfile::TempDir,
    store: SessionStore,
    id: SessionId,
    mac: Arc<FakeMac>,
    workspace: Entity<Workspace>,
    main: VisualTestContext,
}

impl Test {
    /// A draft with a window chosen, so that Start is possible.
    fn ready(cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(crate::bind_keys);
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = store.create("Book a slot", "").unwrap();
        let mac = Arc::new(FakeMac::default());
        mac.state().granted = Permission::ALL.to_vec();
        mac.state().windows = vec![window(1, "com.apple.Notes", "Notes", "Shopping")];
        let services = services(root.path(), mac.clone());
        let handle = cx.add_window(|window, cx| Workspace::new(services, window, cx));
        let workspace = handle.root(cx).unwrap();
        let main = VisualTestContext::from_window(handle.into(), cx);
        main.simulate_resize(size(px(960.), px(3000.)));
        main.run_until_parked();
        let mut test = Self {
            root,
            store,
            id,
            mac,
            workspace,
            main,
        };
        test.click("open-0");
        test.click("window-1");
        test
    }

    fn started(cx: &mut TestAppContext) -> Self {
        let mut test = Self::ready(cx);
        test.click("start");
        test
    }

    fn click(&mut self, selector: &'static str) {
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

    fn status(&self) -> Status {
        self.workspace.read_with(&self.main, |workspace, cx| {
            let Screen::Recording(screen) = &workspace.screen else {
                panic!("not recording");
            };
            screen.read(cx).recorder().read(cx).status().clone()
        })
    }

    fn wait(&self, ms: u64) {
        self.main
            .executor()
            .advance_clock(Duration::from_millis(ms));
        self.main.run_until_parked();
    }

    /// Changes what the guard finds, and gives the panel time to show it.
    fn surround(&self, surroundings: Surroundings) {
        self.mac.state().surroundings = surroundings;
        self.wait(500);
    }

    fn recorder(&self) -> Entity<Recorder> {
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

    fn session(&self) -> Session {
        self.store.open(self.id).unwrap()
    }

    fn dir(&self) -> PathBuf {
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
    press("tab", &mut test.main);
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
    for state in ["recording", "paused", "suspended", "refused", "failed"] {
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
            "suspended" => surroundings.active = WindowOwnership::Unknown,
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
            let check = Box::new(move || surroundings);
            let recorder =
                cx.new(|cx| Recorder::new(id, "Book a slot".into(), &scope, live, check, cx));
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
