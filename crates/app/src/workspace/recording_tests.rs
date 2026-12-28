//! Recording from Start to review, through the real screens and real files.

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, sync::Arc, time::Duration};

use demonstral_engine::{
    Gap, Interruption, PauseReason, SessionAction, SessionState, SuspendReason,
};
use demonstral_platform::Permission;
use demonstral_policy::{SecureFocus, Surroundings, WindowOwnership};
use demonstral_storage::{Session, SessionId, SessionStore, Status};
use gpui::{
    HeadlessAppContext, Modifiers, TestAppContext, VisualTestContext, WindowAppearance, size,
};
use gpui_platform_apple::AppleTextSystem;

use super::*;
use crate::{
    assets::{BrandAssets, fonts},
    system::{
        System,
        fake::{FakeMac, SAFE, services, window},
    },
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

    /// What the screens say about the state, besides its name.
    fn explanation(&self) -> String {
        self.workspace.read_with(&self.main, |workspace, cx| {
            let Screen::Recording(screen) = &workspace.screen else {
                panic!("not recording");
            };
            let explanation = screen.read(cx).recorder().read(cx).explanation();
            explanation.unwrap_or_default().to_string()
        })
    }

    /// Changes what surrounds the chosen window, and waits until that must have been seen
    /// and shown.
    fn surround(&self, surroundings: Option<Surroundings>) {
        self.mac.state().surroundings = surroundings;
        self.wait(500);
    }

    fn wait(&self, ms: u64) {
        self.main
            .executor()
            .advance_clock(Duration::from_millis(ms));
        self.main.run_until_parked();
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

    click(&mut panel, "pause-or-resume");
    assert_eq!(
        test.status().state,
        SessionState::Paused(PauseReason::Manual)
    );
    test.wait(3000);
    let status = test.status();
    assert_eq!((status.elapsed_ms, status.active_ms), (5000, 2000));

    click(&mut panel, "pause-or-resume");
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

const AWAY: Surroundings = Surroundings {
    active_window: WindowOwnership::Unselected,
    ..SAFE
};

fn suspended(reason: SuspendReason) -> SessionState {
    SessionState::Paused(PauseReason::Suspended(reason))
}

#[gpui::test]
fn leaving_the_window_suspends_and_returning_resumes(cx: &mut TestAppContext) {
    let unknown = Surroundings {
        active_window: WindowOwnership::Unknown,
        ..SAFE
    };
    for (seen, reason, name) in [
        (AWAY, SuspendReason::OutsideScope, "outsideScope"),
        (unknown, SuspendReason::UnknownWindow, "unknownWindow"),
    ] {
        let mut cx = cx.new_app();
        let mut test = Test::started(&mut cx);
        assert_eq!(test.explanation(), "");
        test.surround(Some(seen));
        assert_eq!(test.status().state, suspended(reason));
        assert_eq!(ui::state_label(test.status().state), "Suspended");
        assert!(test.explanation().contains("Recording resumes when"));

        test.surround(Some(SAFE));
        assert_eq!(test.status().state, SessionState::Recording);
        assert!(test.explanation().contains("Resumed"));
        test.click("stop");

        // All that is kept is times and reasons.
        let gap = test.session().journal.gaps()[0];
        let journal = fs::read_to_string(test.dir().join("journal.jsonl")).unwrap();
        let expected = format!(
            r#"{{"record":"lifecycle","atMs":0,"change":"started"}}
{{"record":"lifecycle","atMs":{},"change":{{"paused":{{"suspended":"{name}"}}}}}}
{{"record":"lifecycle","atMs":{},"change":"resumed"}}
{{"record":"lifecycle","atMs":1000,"change":"stopped"}}
"#,
            gap.start_ms,
            gap.end_ms.unwrap()
        );
        assert_eq!(journal, expected);
    }
}

#[gpui::test]
fn other_risks_suspend_until_the_user_resumes(cx: &mut TestAppContext) {
    let secure_field = Surroundings {
        secure_focus: SecureFocus::Yes,
        ..SAFE
    };
    let secure_input = Surroundings {
        secure_input: true,
        ..SAFE
    };
    let closed = Surroundings {
        window_exists: false,
        ..AWAY
    };
    for (seen, reason, words) in [
        (
            Some(secure_field),
            SuspendReason::SecureField,
            "password field",
        ),
        (
            Some(secure_input),
            SuspendReason::SecureInput,
            "protecting what is typed",
        ),
        (Some(closed), SuspendReason::WindowClosed, "has closed"),
        (None, SuspendReason::PolicyUnavailable, "could not check"),
    ] {
        let mut cx = cx.new_app();
        let test = Test::started(&mut cx);
        let mut panel = test.panel().unwrap();
        test.surround(seen);
        assert_eq!(test.status().state, suspended(reason));
        assert!(test.explanation().contains(words), "{}", test.explanation());

        // Refused, and says so, for as long as the reason applies.
        click(&mut panel, "pause-or-resume");
        assert_eq!(test.status().state, suspended(reason));
        assert!(test.explanation().starts_with("Can't resume yet."));
        assert!(test.explanation().contains(words));

        test.surround(Some(SAFE));
        assert_eq!(test.status().state, suspended(reason));
        assert!(!test.explanation().contains("Can't resume"));
        click(&mut panel, "pause-or-resume");
        assert_eq!(test.status().state, SessionState::Recording);
        assert_eq!(test.explanation(), "");
    }
}

#[gpui::test]
fn a_revoked_permission_suspends_until_it_is_back_and_the_user_resumes(cx: &mut TestAppContext) {
    for permission in Permission::ALL {
        let mut cx = cx.new_app();
        let mut test = Test::started(&mut cx);
        test.mac
            .state()
            .granted
            .retain(|other| *other != permission);
        test.wait(500);
        let lost = suspended(SuspendReason::PermissionLost);
        assert_eq!(test.status().state, lost);
        assert!(test.explanation().contains("permission was turned off"));
        test.click("pause-or-resume");
        assert_eq!(test.status().state, lost);
        assert!(test.explanation().starts_with("Can't resume yet."));

        test.mac.state().granted = Permission::ALL.to_vec();
        test.wait(500);
        assert_eq!(test.status().state, lost);
        test.click("pause-or-resume");
        assert_eq!(test.status().state, SessionState::Recording);
    }
}

#[gpui::test]
fn a_manual_pause_is_never_ended_automatically(cx: &mut TestAppContext) {
    let manual = SessionState::Paused(PauseReason::Manual);
    let mut test = Test::started(cx);
    test.click("pause-or-resume");
    test.surround(Some(AWAY));
    test.surround(Some(SAFE));
    assert_eq!(test.status().state, manual);
    test.click("pause-or-resume");

    // Pause also works while a suspension would end by itself.
    test.surround(Some(AWAY));
    test.click("pause-or-resume");
    test.surround(Some(SAFE));
    assert_eq!(test.status().state, manual);

    // Resuming from Demonstral's own window waits for the chosen one.
    test.surround(Some(AWAY));
    test.click("pause-or-resume");
    assert_eq!(test.status().state, suspended(SuspendReason::OutsideScope));
    test.surround(Some(SAFE));
    assert_eq!(test.status().state, SessionState::Recording);
}

#[gpui::test]
fn looks_are_told_whether_the_panel_has_the_keyboard(cx: &mut TestAppContext) {
    let test = Test::started(cx);
    let mut panel = test.panel().unwrap();
    for _ in 0..2 {
        panel.update(|window, _| window.activate_window());
        test.wait(200);
        assert!(test.mac.state().panel_has_keyboard);
        panel.deactivate_window();
        test.wait(200);
        assert!(!test.mac.state().panel_has_keyboard);
    }
}

#[gpui::test]
fn a_suspended_recording_can_be_stopped(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.surround(Some(AWAY));
    test.click("stop");
    let session = test.session();
    assert_eq!(session.summary.state, SessionState::Review);
    assert_eq!(session.journal.gaps()[0].end_ms, Some(500));
}

#[gpui::test]
fn the_main_window_has_the_same_controls_and_stays_on_the_recording(cx: &mut TestAppContext) {
    let mut test = Test::started(cx);
    test.click("pause-or-resume");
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
            test.click("pause-or-resume");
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
    click(&mut panel, "pause-or-resume");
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
    assert!(panel.debug_bounds("pause-or-resume").is_none());
    click(&mut panel, "close");
    assert!(test.panel().is_none());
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
    let mac = FakeMac::default();
    mac.state().granted = Permission::ALL.to_vec();
    for state in ["recording", "paused", "suspended", "failed"] {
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
        if state == "suspended" {
            // The longest explanation.
            let seen = Surroundings {
                active_window: WindowOwnership::Unknown,
                ..SAFE
            };
            mac.state().surroundings = Some(seen);
            live.check(Some(seen), now, now);
        } else if state != "recording" {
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
            cx.new(|cx| {
                Recorder::new(
                    id,
                    "Book a slot".into(),
                    &scope,
                    live,
                    &mac as &dyn System,
                    cx,
                )
            })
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
