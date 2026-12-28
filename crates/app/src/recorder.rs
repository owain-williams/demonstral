//! The recording in progress: its controls, and the panel that stays above other apps.
//!
//! Pause and stop take effect in memory at once. Saving them happens in the background.
//!
//! A guard checks the surroundings in the background for as long as the recording lasts, and
//! suspends or resumes it. While the recording is paused, its results are only used to decide
//! whether Resume is allowed. Screenshots are taken in the background too, see `sampling`.

use std::{any::Any, sync::Arc, thread, time::Duration};

use demonstral_engine::{
    HumanLabel, InvalidTransition, PauseReason, Scope, SessionState, SuspendReason, WindowContext,
};
use demonstral_platform::AppWindow;
use demonstral_storage::{LiveRecording, ResumeRefused, SessionId, Status};
use gpui::{
    AnyElement, App, Bounds, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight,
    KeyBinding, Pixels, SharedString, Size, Subscription, Task, TitlebarOptions, Window,
    WindowBounds, WindowHandle, WindowKind, WindowOptions, actions, div, point, prelude::*, px,
    size, text,
};

use crate::{
    capture::Capture,
    library::recording_availability,
    sampling::sample,
    system::{Check, Observing, System, Watch},
    text_input::TextInput,
    theme::{self, CurrentAppearance, TOKENS},
    ui,
    workspace::{FocusNext, FocusPrevious},
};

actions!(
    recorder,
    [
        /// Adds a checkpoint while its label is being written.
        AddCheckpoint
    ]
);

const KEY_CONTEXT: &str = "Recorder";

pub fn key_bindings() -> impl IntoIterator<Item = KeyBinding> {
    // Only while typing: on a button, Return presses that button.
    [KeyBinding::new(
        "enter",
        AddCheckpoint,
        Some("Recorder > TextInput"),
    )]
}

/// How often the times on screen are brought up to date.
const TICK: Duration = Duration::from_millis(250);
/// The pause between two checks of the surroundings.
const CHECK: Duration = Duration::from_millis(100);
/// Distance between the panel and the edges of the display.
const MARGIN: f32 = 24.;
const PANEL_WIDTH: f32 = 320.;
const PANEL_HEIGHT: f32 = 600.;

pub enum RecorderEvent {
    /// Nothing more will be recorded, and everything that could be saved is.
    Ended,
}

pub struct Recorder {
    pub id: SessionId,
    name: SharedString,
    app: SharedString,
    /// When recording started.
    title: SharedString,
    scope: Scope,
    /// Asks for the title it has now.
    current_title: Box<dyn Fn() -> Option<String>>,
    live: Arc<LiveRecording>,
    status: Status,
    /// Why the last press of Resume did nothing.
    refused: Option<SuspendReason>,
    /// The last press of Checkpoint added nothing.
    checkpoint_failed: bool,
    /// Whether the keyboard shortcut could be registered.
    has_shortcut: bool,
    /// Registered until this is dropped. `None` once the recording has ended.
    shortcut: Option<Box<dyn Any>>,
    _presses: Task<()>,
    /// Observes clicks. `None` once the recording has ended.
    observer: Option<Box<dyn Observing>>,
    _guard: Task<()>,
    _sampling: Task<()>,
    _tick: Task<()>,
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
        let scope = Scope::Window(window.id);
        let mut capture = Capture::new(
            live.clone(),
            window.app.name.clone(),
            scope,
            cx.background_executor().clone(),
        );
        let Watch {
            check,
            camera,
            title: current_title,
            observer,
        } = system.watch(window, Box::new(move |input| capture.receive(input)));
        let guard = guard(live.clone(), check, cx);
        let sampling = sample(live.clone(), camera, cx);
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let active = this.update(cx, |this, cx| {
                    // In case the guard is stuck.
                    if this.live.expire(cx.background_executor().now()) {
                        this.save(cx);
                    }
                    this.refresh(cx);
                    this.is_active()
                });
                if !active.unwrap_or(false) {
                    break;
                }
            }
        });
        // The press can arrive while GPUI is busy, so it is only passed on.
        let (press, pressed) = async_channel::unbounded();
        let shortcut = system.shortcut(Box::new(move || {
            // Fails only if the recorder is gone.
            let _ = press.try_send(());
        }));
        let presses = cx.spawn(async move |this, cx| {
            while pressed.recv().await.is_ok() {
                if this.update(cx, |this, cx| this.toggle(cx)).is_err() {
                    break;
                }
            }
        });
        let quit = cx.on_app_quit(|this, cx| {
            // Fails only if it was stopped already.
            let _ = this.end(cx);
            this.observer = None;
            this.shortcut = None;
            // GPUI gives the returned future only a moment, so wait here. Encoding and writing
            // still happen on another thread, as they do everywhere else.
            thread::scope(|scope| {
                scope.spawn(|| this.live.save());
            });
            async {}
        });
        Self {
            id,
            name: name.into(),
            app: window.app.name.clone().into(),
            title: ui::window_title(window),
            scope,
            current_title,
            status: live.status(cx.background_executor().now()),
            live,
            refused: None,
            checkpoint_failed: false,
            has_shortcut: shortcut.is_some(),
            shortcut,
            _presses: presses,
            observer: Some(observer),
            _guard: guard,
            _sampling: sampling,
            _tick: tick,
            _quit: quit,
        }
    }

    fn is_active(&self) -> bool {
        self.status.state.is_active()
    }

    /// Never resumes, even if the guard has suspended the recording since the button was
    /// drawn. A suspension that needs an explicit Resume is then left as it is.
    pub fn pause(&mut self, cx: &mut Context<Self>) {
        self.refused = None;
        let paused = self.live.pause(cx.background_executor().now());
        self.changed(paused.is_ok(), cx);
    }

    pub fn resume(&mut self, cx: &mut Context<Self>) {
        let resumed = self.live.resume(cx.background_executor().now());
        self.refused = match resumed {
            Err(ResumeRefused::Unsafe(reason)) => Some(reason),
            _ => None,
        };
        self.changed(resumed.is_ok(), cx);
    }

    /// Does what the button now on screen would do. Going by that, and not by a state that is
    /// not shown yet, means that a press meant as Pause never resumes.
    fn toggle(&mut self, cx: &mut Context<Self>) {
        match self.status.state {
            state if can_pause(state) => self.pause(cx),
            SessionState::Paused(_) => self.resume(cx),
            _ => {}
        }
    }

    /// Marks this moment. Returns whether that was accepted.
    pub fn checkpoint(&mut self, label: &str, cx: &mut Context<Self>) -> bool {
        let now = cx.background_executor().now();
        // Before asking for the title: that is none of our business during a pause.
        let is_recording = self.live.interval().is_some();
        let added = is_recording && {
            let window = WindowContext {
                app: self.app.to_string(),
                title: (self.current_title)(),
            };
            let label = HumanLabel::new(label);
            self.live.checkpoint(now, self.scope, label, window).is_ok()
        };
        self.checkpoint_failed = !added;
        // Also if it was refused, because that can leave a mark. Saving nothing is harmless.
        self.changed(true, cx);
        added
    }

    fn can_checkpoint(&self) -> bool {
        self.status.state == SessionState::Recording
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let stopped = self.end(cx);
        self.changed(stopped.is_ok(), cx);
    }

    /// Stops, after marking the clicks that will now never be looked at.
    fn end(&self, cx: &App) -> Result<(), InvalidTransition> {
        for missed in self
            .observer
            .iter()
            .flat_map(|observer| observer.unfinished())
        {
            self.live
                .mark_incomplete(missed.from, missed.until, missed.cause);
        }
        self.live.stop(cx.background_executor().now())
    }

    /// `changed` is false if the recording ended after the button was drawn.
    fn changed(&mut self, changed: bool, cx: &mut Context<Self>) {
        if changed {
            self.save(cx);
        }
        self.refresh(cx);
    }

    fn save(&self, cx: &mut Context<Self>) {
        let live = self.live.clone();
        let save = cx.background_spawn(async move { live.save() });
        cx.spawn(async move |this, cx| {
            save.await;
            this.update(cx, |this, cx| this.refresh(cx)).ok();
        })
        .detach();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let was_active = self.is_active();
        self.status = self.live.status(cx.background_executor().now());
        if self.status.risk != self.refused {
            self.refused = None;
        }
        if matches!(self.status.state, SessionState::Stopping) || !self.is_active() {
            self.observer = None;
            self.shortcut = None;
        }
        if !self.can_checkpoint() {
            self.checkpoint_failed = false;
        }
        if was_active && !self.is_active() {
            cx.emit(RecorderEvent::Ended);
        }
        cx.notify();
    }

    /// Why the recording could not go on, if it could not be saved.
    pub fn problem(&self) -> Option<SharedString> {
        let problem = self.status.problem.as_ref()?;
        Some(format!("{problem} What was saved before that is kept.").into())
    }

    /// What the user should know about a suspension, or about a press that did nothing.
    pub fn explanation(&self) -> Option<SharedString> {
        match (self.refused, self.status.state) {
            (Some(reason), SessionState::Paused(_)) => {
                Some(format!("Can't resume yet. {}", ui::suspend_reason(reason)).into())
            }
            (None, SessionState::Paused(PauseReason::Suspended(reason))) => {
                Some(ui::suspend_reason(reason).into())
            }
            (_, SessionState::Recording) if self.checkpoint_failed => {
                Some("Checkpoint not added. Try again in a moment.".into())
            }
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn status(&self) -> &Status {
        &self.status
    }

    #[cfg(test)]
    pub fn live(&self) -> &LiveRecording {
        &self.live
    }

    #[cfg(test)]
    pub fn shared_live(&self) -> Arc<LiveRecording> {
        self.live.clone()
    }

    #[cfg(test)]
    pub fn stop_guard(&mut self) {
        self._guard = Task::ready(());
    }
}

/// Checks the surroundings until the recording ends. A change takes effect at once, without
/// waiting for the UI thread or the disk.
fn guard(live: Arc<LiveRecording>, mut check: Check, cx: &App) -> Task<()> {
    let executor = cx.background_executor().clone();
    cx.background_spawn(async move {
        while live.status(executor.now()).state.is_active() {
            let surroundings = check();
            if live.check(surroundings, executor.now()) {
                let live = live.clone();
                executor.spawn(async move { live.save() }).detach();
            }
            executor.timer(CHECK).await;
        }
    })
}

/// Whether the user is offered Pause instead of Resume. That includes a suspension that ends
/// by itself, because pausing is how to prevent that.
fn can_pause(state: SessionState) -> bool {
    match state {
        SessionState::Recording => true,
        SessionState::Paused(PauseReason::Suspended(reason)) => reason.resumes_by_itself(),
        _ => false,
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

fn explanation(recorder: &Recorder) -> Option<Div> {
    let text = recorder.explanation()?;
    Some(div().child(text!(id = "explanation", text)))
}

fn shortcut(recorder: &Recorder, cx: &App) -> Div {
    let (id, text, color) = if recorder.has_shortcut {
        (
            "shortcut",
            "Control-Option-Command-P pauses and resumes from any app.",
            theme::colors(cx).muted,
        )
    } else {
        (
            "shortcut-unavailable",
            "Shortcut unavailable: macOS did not accept Control-Option-Command-P, perhaps \
             because another app uses it. Use the buttons here to pause and resume.",
            theme::colors(cx).foreground,
        )
    };
    div()
        .text_color(color)
        .debug_selector(|| id.into())
        .child(text!(id = "shortcut", text))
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

/// `toggle_focus` keeps the focus when Pause and Resume replace each other. They have
/// different IDs, so that a click begun on one can never end on the other.
fn controls(recorder: &Entity<Recorder>, toggle_focus: &FocusHandle, cx: &App) -> Div {
    let target = recorder.clone();
    let toggle = match recorder.read(cx).status.state {
        state if can_pause(state) => control("pause", "Pause", cx, move |cx| {
            target.update(cx, |recorder, cx| recorder.pause(cx));
        }),
        SessionState::Paused(_) => main_control("resume", "Resume", cx, move |cx| {
            target.update(cx, |recorder, cx| recorder.resume(cx));
        }),
        // Already stopping.
        _ => return div(),
    };
    let stopped = recorder.clone();
    div()
        .flex()
        .gap(px(12.))
        .child(toggle.track_focus(toggle_focus))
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
    toggle_focus: FocusHandle,
}

impl RecordingScreen {
    pub fn new(recorder: Entity<Recorder>, cx: &mut Context<Self>) -> Self {
        cx.observe(&recorder, |_, _, cx| cx.notify()).detach();
        Self {
            recorder,
            toggle_focus: cx.focus_handle().tab_stop(true),
        }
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
            .children(explanation(recorder).map(|text| text.max_w(px(640.))))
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
            .child(controls(&self.recorder, &self.toggle_focus, cx))
            .child(shortcut(recorder, cx).max_w(px(640.)))
            .child(div().max_w(px(640.)).text_color(muted).child(text!(
                "The recorder panel has the same controls and a Checkpoint button, which marks a \
                 moment that matters. It stays above other apps. Closing \
                 the panel, closing this window or quitting Demonstral stops the recording and \
                 saves it."
            )))
            .child(div().max_w(px(640.)).child(text!(recording_availability())))
    }
}

/// The small window that stays above other apps during a recording.
pub struct Panel {
    recorder: Entity<Recorder>,
    label: Entity<TextInput>,
    focus_handle: FocusHandle,
    toggle_focus: FocusHandle,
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
        let closing = recorder.clone();
        window.on_window_should_close(cx, move |_, cx| {
            closing.update(cx, |recorder, cx| recorder.stop(cx));
            true
        });
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self {
            recorder,
            label: cx.new(|cx| TextInput::new("Checkpoint label (optional)", cx)),
            focus_handle,
            toggle_focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// Keeps the label if the checkpoint was not accepted.
    fn add_checkpoint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.label.read(cx).text().clone();
        let added = self
            .recorder
            .update(cx, |recorder, cx| recorder.checkpoint(&text, cx));
        if added {
            self.label.update(cx, |label, cx| label.clear(window, cx));
        }
    }

    fn checkpoint(&self, cx: &Context<Self>) -> Div {
        let muted = theme::colors(cx).muted;
        let can_checkpoint = self.recorder.read(cx).can_checkpoint();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_color(muted)
                    .child(text!(id = "label", "Checkpoint label (optional)")),
            )
            .child(
                div()
                    .debug_selector(|| "checkpoint-label".into())
                    .child(self.label.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(if can_checkpoint {
                        ui::secondary_button(
                            "checkpoint",
                            "Checkpoint",
                            cx,
                            cx.listener(|this, _, window, cx| this.add_checkpoint(window, cx)),
                        )
                        .debug_selector(|| "checkpoint".into())
                    } else {
                        ui::unavailable_button("no-checkpoint", "Checkpoint", cx)
                            .debug_selector(|| "no-checkpoint".into())
                    })
                    .when(!can_checkpoint, |row| {
                        row.child(
                            div()
                                .text_color(muted)
                                .child(text!(id = "why", "Only while recording")),
                        )
                    }),
            )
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
            .children(explanation(recorder))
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
            .child(controls(&self.recorder, &self.toggle_focus, cx))
            .child(shortcut(recorder, cx))
            .child(self.checkpoint(cx))
            .into_any_element()
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme::colors(cx);
        div()
            .id("panel")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &AddCheckpoint, window, cx| {
                this.add_checkpoint(window, cx);
            }))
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
