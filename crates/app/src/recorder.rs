//! The recording in progress: its controls, and the panel that stays above other apps.
//!
//! Pause and stop take effect in memory at once. Saving them happens in the background.

use std::{sync::Arc, time::Duration};

use demonstral_engine::{InvalidTransition, SessionState};
use demonstral_platform::AppWindow;
use demonstral_storage::{LiveRecording, SessionId, Status};
use gpui::{
    AnyElement, App, Bounds, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight, Pixels,
    SharedString, Size, Subscription, Task, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowKind, WindowOptions, div, point, prelude::*, px, size, text,
};

use crate::{
    library::recording_availability,
    theme::{self, CurrentAppearance, TOKENS},
    ui,
    workspace::{FocusNext, FocusPrevious},
};

/// How often the times on screen are brought up to date.
const TICK: Duration = Duration::from_millis(250);
/// Distance between the panel and the edges of the display.
const MARGIN: f32 = 24.;
const PANEL_WIDTH: f32 = 320.;
const PANEL_HEIGHT: f32 = 252.;

pub enum RecorderEvent {
    /// Nothing more will be recorded, and everything that could be saved is.
    Ended,
}

pub struct Recorder {
    pub id: SessionId,
    name: SharedString,
    app: SharedString,
    title: SharedString,
    live: Arc<LiveRecording>,
    status: Status,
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
        cx: &mut Context<Self>,
    ) -> Self {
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
            _tick: tick,
            _quit: quit,
        }
    }

    fn is_active(&self) -> bool {
        self.status.state.is_active()
    }

    fn pause_or_resume(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let changed = if self.live.interval().is_some() {
            self.live.pause(now)
        } else {
            self.live.resume(now)
        };
        self.changed(changed, cx);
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

    #[cfg(test)]
    pub fn status(&self) -> &Status {
        &self.status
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
    let toggle = |label, button: fn(_, _, &App, _) -> _| {
        let recorder = recorder.clone();
        button("pause-or-resume", label, cx, move |cx: &mut App| {
            recorder.update(cx, |recorder, cx| recorder.pause_or_resume(cx));
        })
    };
    let toggle = match recorder.read(cx).status.state {
        SessionState::Recording => toggle("Pause", control),
        SessionState::Paused(_) => toggle("Resume", main_control),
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
