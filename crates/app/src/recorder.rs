//! The recording in progress: its controls, and the panel that stays above other apps.
//!
//! Pause and stop take effect in memory at once. Saving them happens in the background, and
//! so does watching over the chosen window, which suspends the recording by itself.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use demonstral_engine::{InvalidTransition, PauseReason, SessionState, SuspendReason};
use demonstral_platform::{AppWindow, Watcher};
use demonstral_policy::Surroundings;
use demonstral_storage::{CHECK_LIMIT, CannotResume, LiveRecording, SessionId, Status};
use gpui::{
    AnyElement, App, BackgroundExecutor, Bounds, Context, Div, Entity, EventEmitter, FocusHandle,
    FontWeight, Pixels, SharedString, Size, Subscription, Task, TitlebarOptions, Window,
    WindowBounds, WindowHandle, WindowKind, WindowOptions, div, point, prelude::*, px, size, text,
};

use crate::{
    library::recording_availability,
    system::{System, Watch},
    theme::{self, CurrentAppearance, TOKENS},
    ui,
    workspace::{FocusNext, FocusPrevious},
};

/// How often the times on screen are brought up to date.
const TICK: Duration = Duration::from_millis(250);
/// The pause between two looks at what surrounds the chosen window.
const LOOK: Duration = Duration::from_millis(100);
// The time without a check runs from the start of one look to the end of the next. Two slow
// ones must fit, or the watchdog would demand Resume for an app that is only slow.
const _: () =
    assert!(2 * Watcher::LIMIT.as_millis() + LOOK.as_millis() + 150 <= CHECK_LIMIT.as_millis(),);
/// Distance between the panel and the edges of the display.
const MARGIN: f32 = 24.;
const PANEL_WIDTH: f32 = 320.;
/// Room for the longest explanation without hiding the buttons.
const PANEL_HEIGHT: f32 = 380.;

pub enum RecorderEvent {
    /// Nothing more will be recorded, and everything that could be saved is.
    Ended,
}

/// Watches over the chosen window, one look at a time.
#[derive(Clone)]
struct Guard {
    watch: Arc<Mutex<Box<dyn Watch>>>,
    panel_has_keyboard: Arc<AtomicBool>,
    executor: BackgroundExecutor,
}

impl Guard {
    /// What is there now, and when looking began. Never call this on the UI thread.
    fn look(&self) -> (Option<Surroundings>, Instant) {
        let mut watch = self.watch.lock().expect("looking does not panic");
        let began = self.executor.now();
        (watch.look(&self.panel_has_keyboard), began)
    }

    /// Suspends and resumes the recording until it is over.
    async fn run(self, live: Arc<LiveRecording>) {
        while live.status(self.executor.now()).state.is_active() {
            let (seen, began) = self.look();
            if live.check(seen, began, self.executor.now()) {
                self.save(&live);
            }
            self.executor.timer(LOOK).await;
        }
    }

    /// Suspends the recording if looking gets stuck, for example on an app that does not
    /// reply. Has to run apart from `run` for that.
    async fn run_watchdog(self, live: Arc<LiveRecording>) {
        while live.status(self.executor.now()).state.is_active() {
            if live.suspend_if_unchecked(self.executor.now()) {
                self.save(&live);
            }
            self.executor.timer(TICK).await;
        }
    }

    /// Does not wait, so that a slow disk cannot hold up the next look.
    fn save(&self, live: &Arc<LiveRecording>) {
        let live = live.clone();
        self.executor.spawn(async move { live.save() }).detach();
    }
}

pub struct Recorder {
    pub id: SessionId,
    name: SharedString,
    app: SharedString,
    title: SharedString,
    live: Arc<LiveRecording>,
    status: Status,
    guard: Guard,
    /// The user pressed Resume, but the recording could not go on.
    is_refused: bool,
    _tick: Task<()>,
    _guard: [Task<()>; 2],
    _quit: Subscription,
}

impl EventEmitter<RecorderEvent> for Recorder {}

impl Recorder {
    pub fn new(
        id: SessionId,
        name: String,
        window: &AppWindow,
        live: Arc<LiveRecording>,
        system: &dyn System,
        cx: &mut Context<Self>,
    ) -> Self {
        let executor = cx.background_executor().clone();
        let guard = Guard {
            watch: Arc::new(Mutex::new(system.watch(window))),
            panel_has_keyboard: Arc::default(),
            executor: executor.clone(),
        };
        let guarding = [
            executor.spawn(guard.clone().run(live.clone())),
            executor.spawn(guard.clone().run_watchdog(live.clone())),
        ];
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let active = this.update(cx, |this, cx| {
                    this.refresh(cx);
                    this.is_active()
                });
                if !active.unwrap_or(false) {
                    break;
                }
            }
        });
        let quit = cx.on_app_quit(|this, cx| {
            // Fails only if it was stopped already.
            let _ = this.live.stop(cx.background_executor().now());
            // GPUI gives the returned future only a moment, so wait for the disk here.
            this.live.save();
            async {}
        });
        Self {
            id,
            name: name.into(),
            app: window.app.name.clone().into(),
            title: ui::window_title(window),
            status: live.status(cx.background_executor().now()),
            live,
            guard,
            is_refused: false,
            _tick: tick,
            _guard: guarding,
            _quit: quit,
        }
    }

    fn is_active(&self) -> bool {
        self.status.state.is_active()
    }

    fn pause(&mut self, cx: &mut Context<Self>) {
        let paused = self.live.pause(cx.background_executor().now());
        self.changed(paused, cx);
    }

    /// Looks around first, because what the last look found may be out of date.
    fn resume(&mut self, cx: &mut Context<Self>) {
        let (guard, live) = (self.guard.clone(), self.live.clone());
        let resume = cx.background_spawn(async move {
            let (seen, began) = guard.look();
            let resumed = live.resume(seen, began, guard.executor.now());
            if resumed.is_ok() {
                guard.save(&live);
            }
            resumed
        });
        cx.spawn(async move |this, cx| {
            let resumed = resume.await;
            this.update(cx, |this, cx| {
                this.is_refused = matches!(resumed, Err(CannotResume::Unsafe(_)));
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let stopped = self.live.stop(cx.background_executor().now());
        self.changed(stopped, cx);
    }

    fn changed(&mut self, changed: Result<(), InvalidTransition>, cx: &mut Context<Self>) {
        // Refused if the recording ended after the button was drawn.
        if changed.is_ok() {
            let live = self.live.clone();
            let save = cx.background_spawn(async move { live.save() });
            cx.spawn(async move |this, cx| {
                save.await;
                this.update(cx, |this, cx| this.refresh(cx)).ok();
            })
            .detach();
        }
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let was_active = self.is_active();
        self.status = self.live.status(cx.background_executor().now());
        self.is_refused &= self.refusal().is_some();
        if was_active && !self.is_active() {
            cx.emit(RecorderEvent::Ended);
        }
        cx.notify();
    }

    /// What would refuse an explicit Resume now.
    fn refusal(&self) -> Option<SuspendReason> {
        match self.status.state {
            SessionState::Paused(reason) if needs_resume(reason) => self
                .status
                .risk
                .filter(|risk| !risk.resumes_automatically()),
            _ => None,
        }
    }

    /// Why the recording is not going on, or that it went on by itself.
    pub fn explanation(&self) -> Option<SharedString> {
        if self.is_refused
            && let Some(reason) = self.refusal()
        {
            return Some(format!("Can't resume yet. {}", explain(reason)).into());
        }
        match self.status.state {
            SessionState::Paused(PauseReason::Suspended(reason)) => Some(explain(reason).into()),
            SessionState::Recording if self.status.resumed_automatically => {
                Some("Resumed, because you are back in the chosen window.".into())
            }
            _ => None,
        }
    }

    /// Why the recording could not go on, if it could not be saved.
    pub fn problem(&self) -> Option<SharedString> {
        let problem = self.status.problem.as_ref()?;
        Some(format!("{problem} What was saved before that is kept.").into())
    }

    #[cfg(test)]
    pub fn status(&self) -> &Status {
        &self.status
    }
}

/// Whether only the user can end this pause.
fn needs_resume(reason: PauseReason) -> bool {
    match reason {
        PauseReason::Manual => true,
        PauseReason::Suspended(reason) => !reason.resumes_automatically(),
    }
}

/// What is wrong and what to do about it. Never says anything about other windows.
fn explain(reason: SuspendReason) -> &'static str {
    match reason {
        SuspendReason::OutsideScope => {
            "Another window is active. Recording resumes when you return to the chosen window."
        }
        SuspendReason::UnknownWindow => {
            "Demonstral can't confirm that the active window, menu or dialog belongs to the \
             chosen window. Recording resumes when you return to it."
        }
        SuspendReason::PermissionLost => {
            "A permission was turned off. Turn on Screen Recording, Accessibility and Input \
             Monitoring in System Settings, then press Resume."
        }
        SuspendReason::WindowClosed => {
            "The chosen window has closed. Press Stop to save what was recorded."
        }
        SuspendReason::SecureField => "A password field is in use. Leave it, then press Resume.",
        SuspendReason::SecureInput => {
            "An app is protecting what is typed, as password prompts do. When that is over, \
             press Resume."
        }
        SuspendReason::PolicyUnavailable => {
            "Demonstral could not check whether it is safe to record. Press Resume to try again."
        }
    }
}

/// The state in words. The brand colour marks recording, but never says it alone.
fn state(state: SessionState, cx: &App) -> Div {
    let colors = theme::colors(cx);
    let chip = div()
        .px(px(12.))
        .py(px(4.))
        .border_1()
        .rounded(px(TOKENS.radius.control))
        .font_weight(FontWeight::BOLD)
        .child(text!(id = "state", ui::state_label(state)));
    div().flex().child(if state == SessionState::Recording {
        chip.bg(colors.primary)
            .border_color(colors.primary)
            .text_color(colors.primary_foreground)
    } else {
        chip.border_color(colors.muted)
    })
}

fn figures(status: &Status, cx: &App) -> Div {
    let colors = theme::colors(cx);
    let figures = [
        ("Elapsed", ui::format_duration(status.elapsed_ms)),
        ("Active", ui::format_duration(status.active_ms)),
        ("Steps", status.steps.to_string()),
    ];
    div()
        .flex()
        .gap(px(24.))
        .children(figures.into_iter().map(|(label, value)| {
            div()
                .child(
                    div()
                        .text_color(colors.muted)
                        .child(text!(id = label, label)),
                )
                .child(
                    div()
                        .font_family(TOKENS.font.mono.family.clone())
                        .text_size(px(TOKENS.type_size.body_large))
                        .child(text!(id = (label, 1_usize), value)),
                )
        }))
}

fn controls(recorder: &Entity<Recorder>, cx: &App) -> Div {
    // Does what its label says even if the state has changed since it was drawn.
    let toggle =
        |label, button: fn(_, _, &App, _) -> _, act: fn(&mut Recorder, &mut Context<Recorder>)| {
            let recorder = recorder.clone();
            button("pause-or-resume", label, cx, move |cx: &mut App| {
                recorder.update(cx, act);
            })
        };
    let toggle = match recorder.read(cx).status.state {
        SessionState::Paused(reason) if needs_resume(reason) => {
            toggle("Resume", main_control, Recorder::resume)
        }
        // While it waits to go on by itself, Pause keeps it from doing so.
        SessionState::Recording | SessionState::Paused(_) => {
            toggle("Pause", control, Recorder::pause)
        }
        // Already stopping.
        _ => return div(),
    };
    let stopped = recorder.clone();
    div()
        .flex()
        .gap(px(12.))
        .child(toggle)
        .child(control("stop", "Stop", cx, move |cx| {
            stopped.update(cx, |recorder, cx| recorder.stop(cx));
        }))
}

type Button = gpui::Stateful<Div>;

fn control(
    id: &'static str,
    label: &'static str,
    cx: &App,
    act: impl Fn(&mut App) + 'static,
) -> Button {
    ui::secondary_button(id, label, cx, move |_, _, cx| act(cx)).debug_selector(|| id.into())
}

fn main_control(
    id: &'static str,
    label: &'static str,
    cx: &App,
    act: impl Fn(&mut App) + 'static,
) -> Button {
    ui::primary_button(id, label, cx, move |_, _, cx| act(cx)).debug_selector(|| id.into())
}

/// What the app's own window shows during a recording.
pub struct RecordingScreen {
    recorder: Entity<Recorder>,
}

impl RecordingScreen {
    pub fn new(recorder: Entity<Recorder>, cx: &mut Context<Self>) -> Self {
        cx.observe(&recorder, |_, _, cx| cx.notify()).detach();
        Self { recorder }
    }

    pub fn recorder(&self) -> &Entity<Recorder> {
        &self.recorder
    }
}

impl Render for RecordingScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = theme::colors(cx).muted;
        let recorder = self.recorder.read(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(ui::heading("title", 1, recorder.name.clone()))
            .child(state(recorder.status.state, cx))
            .children(recorder.explanation().map(|explanation| {
                div()
                    .max_w(px(640.))
                    .child(text!(id = "explanation", explanation))
            }))
            .child(
                div()
                    .child(
                        div()
                            .text_color(muted)
                            .child(text!("Window being recorded")),
                    )
                    .child(text!(
                        id = "window",
                        format!("{}: {}", recorder.app, recorder.title)
                    )),
            )
            .child(figures(&recorder.status, cx))
            .child(controls(&self.recorder, cx))
            .child(div().max_w(px(640.)).text_color(muted).child(text!(
                "The recorder panel has the same controls and stays above other apps. Closing \
                 the panel, closing this window or quitting Demonstral stops the recording and \
                 saves it."
            )))
            .child(div().max_w(px(640.)).child(text!(recording_availability())))
    }
}

/// The small window that stays above other apps during a recording.
pub struct Panel {
    recorder: Entity<Recorder>,
    focus_handle: FocusHandle,
}

impl Panel {
    pub fn size() -> Size<Pixels> {
        size(px(PANEL_WIDTH), px(PANEL_HEIGHT))
    }

    /// Opens the panel at the top right of the display that shows `window`.
    pub fn open(
        recorder: Entity<Recorder>,
        window: &Window,
        cx: &mut App,
    ) -> Task<gpui::Result<WindowHandle<Self>>> {
        let display = window.display(cx).or_else(|| cx.primary_display());
        let area = display
            .as_ref()
            .map_or_else(|| window.bounds(), |display| display.visible_bounds());
        let origin = point(
            area.right() - px(PANEL_WIDTH + MARGIN),
            area.top() + px(MARGIN),
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, Self::size()))),
            display_id: display.map(|display| display.id()),
            titlebar: Some(TitlebarOptions {
                title: Some("Demonstral recorder".into()),
                ..Default::default()
            }),
            // Above other apps, on every desktop, and usable without activating Demonstral.
            kind: WindowKind::PopUp,
            focus: false,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| Self::new(recorder, window, cx))
        })
    }

    pub fn new(recorder: Entity<Recorder>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&recorder, |_, _, cx| cx.notify()).detach();
        cx.observe_window_appearance(window, |_, window, cx| {
            cx.set_global(CurrentAppearance(window.appearance()));
            window.refresh();
        })
        .detach();
        // Looks happen on another thread, where the panel must not be asked about its focus.
        let panel_has_keyboard = recorder.read(cx).guard.panel_has_keyboard.clone();
        panel_has_keyboard.store(window.is_window_active(), Ordering::SeqCst);
        cx.observe_window_activation(window, move |_, window, _| {
            panel_has_keyboard.store(window.is_window_active(), Ordering::SeqCst);
        })
        .detach();
        let closing = recorder.clone();
        window.on_window_should_close(cx, move |_, cx| {
            closing.update(cx, |recorder, cx| recorder.stop(cx));
            true
        });
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self {
            recorder,
            focus_handle,
        }
    }

    fn content(&self, cx: &Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let recorder = self.recorder.read(cx);
        let content = div().flex().flex_col().gap(px(16.));
        if let Some(problem) = recorder.problem() {
            return content
                .child(ui::notice("problem", "Recording stopped", problem, cx))
                .child(
                    div().flex().child(
                        ui::secondary_button("close", "Close", cx, |_, window, _| {
                            window.remove_window();
                        })
                        .debug_selector(|| "close".into()),
                    ),
                )
                .into_any_element();
        }
        content
            .child(state(recorder.status.state, cx))
            .children(
                recorder
                    .explanation()
                    .map(|explanation| div().child(text!(id = "explanation", explanation))),
            )
            .child(
                div()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .child(text!(id = "app", recorder.app.clone())),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(colors.muted)
                            .child(text!(id = "title", recorder.title.clone())),
                    ),
            )
            .child(figures(&recorder.status, cx))
            .child(controls(&self.recorder, cx))
            .into_any_element()
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme::colors(cx);
        div()
            .id("panel")
            .track_focus(&self.focus_handle)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .overflow_y_scroll()
            .p(px(16.))
            .bg(colors.background)
            .text_color(colors.foreground)
            .font_family(TOKENS.font.body.family.clone())
            .text_size(px(TOKENS.type_size.body))
            .child(self.content(cx))
    }
}
