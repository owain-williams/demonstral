//! The recording in progress: its controls, and the panel that stays above other apps.
//!
//! Pause and stop take effect in memory at once. Saving them happens in the background.
//!
//! A guard checks the surroundings in the background for as long as the recording lasts, and
//! suspends or resumes it. While the recording is paused, its results are only used to decide
//! whether Resume is allowed. Screenshots are taken in the background too, see `sampling`.

use std::{
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use demonstral_engine::{InvalidTransition, PauseReason, SessionState, SuspendReason};
use demonstral_platform::{AppWindow, Input};
use demonstral_storage::{LiveRecording, NotSuspended, ResumeRefused, SessionId, Status};
use gpui::{
    AnyElement, App, Bounds, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight, Pixels,
    SharedString, Size, Subscription, Task, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowKind, WindowOptions, div, point, prelude::*, px, size, text,
};

use crate::{
    capture::Capture,
    focus::watch_focus,
    library::recording_availability,
    sampling::sample,
    scope::Windows,
    system::{Check, Observing, Services, Waiting, Watch},
    theme::{self, CurrentAppearance, TOKENS},
    ui,
    workspace::{FocusNext, FocusPrevious},
};

/// How often the times on screen are brought up to date.
const TICK: Duration = Duration::from_millis(250);
/// The pause between two checks of the surroundings.
const CHECK: Duration = Duration::from_millis(100);
/// Distance between the panel and the edges of the display.
const MARGIN: f32 = 24.;
const PANEL_WIDTH: f32 = 320.;
const PANEL_HEIGHT: f32 = 460.;

pub enum RecorderEvent {
    /// Nothing more will be recorded, and everything that could be saved is.
    Ended,
}

pub struct Recorder {
    pub id: SessionId,
    name: SharedString,
    services: Services,
    windows: Windows,
    /// The window that the guard found in use although it is not being recorded, if the user can
    /// add it.
    unselected: Arc<Mutex<Option<u32>>>,
    /// The same, as it is shown to the user.
    offered: Option<u32>,
    is_adding: bool,
    /// Why the window that the user wanted to add is not being recorded.
    not_added: Option<SharedString>,
    live: Arc<LiveRecording>,
    status: Status,
    /// Why the last press of Resume did nothing.
    refused: Option<SuspendReason>,
    /// Observes the mouse. `None` once the recording has ended.
    observer: Option<Box<dyn Observing>>,
    /// Has another window recorded.
    extend: Box<dyn Fn(&AppWindow)>,
    _guard: Task<()>,
    _sampling: Task<()>,
    _focus: Task<()>,
    _tick: Task<()>,
    _quit: Subscription,
}

impl EventEmitter<RecorderEvent> for Recorder {}

impl Recorder {
    pub fn new(
        id: SessionId,
        name: String,
        windows: Vec<AppWindow>,
        live: Arc<LiveRecording>,
        services: Services,
        cx: &mut Context<Self>,
    ) -> Self {
        let chosen = windows;
        let windows = Windows::new(chosen.clone());
        let executor = cx.background_executor().clone();
        let mut capture = Capture::new(live.clone(), windows.clone(), executor);
        let handler = Box::new(move |input: Input| capture.receive(input));
        let Watch {
            check,
            waiting,
            camera,
            focus,
            observer,
            extend,
        } = services.system.watch(&chosen, handler);
        let unselected = Arc::default();
        let guard = guard(
            live.clone(),
            windows.clone(),
            Arc::clone(&unselected),
            check,
            waiting,
            cx,
        );
        let sampling = sample(live.clone(), camera, cx);
        let focus = watch_focus(live.clone(), windows.clone(), focus, cx);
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
        let quit = cx.on_app_quit(|this, cx| {
            // Fails only if it was stopped already.
            let _ = this.end(cx);
            this.observer = None;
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
            services,
            windows,
            unselected,
            offered: None,
            is_adding: false,
            not_added: None,
            status: live.status(cx.background_executor().now()),
            live,
            refused: None,
            observer: Some(observer),
            extend,
            _guard: guard,
            _sampling: sampling,
            _focus: focus,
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

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let stopped = self.end(cx);
        self.changed(stopped.is_ok(), cx);
    }

    /// Stops, after marking the input that will now never be looked at.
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

    /// Has the window that was offered recorded from now on. Does nothing if another one is in use
    /// by now, because the user has not seen an offer for that.
    pub fn add_window(&mut self, id: u32, cx: &mut Context<Self>) {
        let is_added = self.windows.all().iter().any(|window| window.id == id);
        if self.is_adding || is_added || *lock(&self.unselected) != Some(id) {
            self.refresh(cx);
            return;
        }
        self.is_adding = true;
        self.not_added = None;
        let (services, windows) = (self.services.clone(), self.windows.clone());
        let find = cx.background_spawn(async move { find_new(&services, &windows, id) });
        cx.spawn(async move |this, cx| {
            let found = find.await;
            this.update(cx, |this, cx| {
                this.is_adding = false;
                let added = found.and_then(|window| {
                    let context = this.windows.context_of_new(&window);
                    let now = cx.background_executor().now();
                    // Before anything can look at the window.
                    this.live
                        .extend_scope(context, now)
                        .map_err(|NotSuspended| "Recording is no longer suspended here.")?;
                    this.windows.add(window.clone());
                    (this.extend)(&window);
                    Ok(())
                });
                match added {
                    // Until the guard has looked again.
                    Ok(()) => *lock(&this.unselected) = None,
                    Err(reason) => {
                        this.not_added = Some(format!("The window was not added. {reason}").into());
                    }
                }
                this.changed(added.is_ok(), cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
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
        let outside = PauseReason::Suspended(SuspendReason::OutsideScope);
        let is_outside = self.status.state == SessionState::Paused(outside);
        let offered = lock(&self.unselected).filter(|_| is_outside);
        let is_other = offered.is_some() && offered != self.offered;
        if is_other || self.status.state == SessionState::Recording {
            self.not_added = None;
        }
        self.offered = offered;
        if matches!(self.status.state, SessionState::Stopping) || !self.is_active() {
            self.observer = None;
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

    /// What the user should know about a suspension, or about a refused Resume.
    pub fn explanation(&self) -> Option<SharedString> {
        match (self.refused, self.status.state) {
            (Some(reason), SessionState::Paused(_)) => {
                Some(format!("Can't resume yet. {}", ui::suspend_reason(reason)).into())
            }
            (None, SessionState::Paused(PauseReason::Suspended(reason))) => {
                Some(ui::suspend_reason(reason).into())
            }
            _ => None,
        }
    }

    /// The window in use, or the one that was used last. Before that is known, all of them.
    fn current(&self) -> (SharedString, SharedString) {
        if let Some(window) = &self.status.window {
            let app = window.app.clone().unwrap_or_default();
            let title = window.title.clone();
            return (app.into(), ui::title_or_untitled(title));
        }
        match &self.windows.all()[..] {
            [window] => (window.app.name.clone().into(), ui::window_title(window)),
            windows => (
                format!("{} windows", windows.len()).into(),
                "None of them has been used yet".into(),
            ),
        }
    }

    #[cfg(test)]
    pub fn offered(&self) -> Option<u32> {
        self.offered
    }

    #[cfg(test)]
    pub fn shown_window(&self) -> (SharedString, SharedString) {
        self.current()
    }

    #[cfg(test)]
    pub fn not_added(&self) -> Option<SharedString> {
        self.not_added.clone()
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

fn lock(unselected: &Mutex<Option<u32>>) -> std::sync::MutexGuard<'_, Option<u32>> {
    unselected
        .lock()
        .expect("nothing panics while holding this")
}

/// The window with this ID, if it may be recorded with the windows chosen before. Otherwise says
/// why not. Can take a moment.
fn find_new(services: &Services, windows: &Windows, id: u32) -> Result<AppWindow, &'static str> {
    let mut open = services.system.windows().into_iter();
    let window = open
        .find(|window| window.id == id)
        .ok_or("It has closed.")?;
    // What the app is called is read again, and so is what the user has blocked.
    let blocked = services
        .blocked_apps
        .load()
        .map_err(|_| "Demonstral cannot tell which apps you blocked.")?;
    if blocked.exclusion(&window.app).is_some() {
        return Err("It belongs to an excluded app.");
    }
    let mut chosen = windows.all().into_iter();
    if !chosen.any(|chosen| chosen.pid == window.pid) {
        return Err("It does not belong to an app that you chose.");
    }
    Ok(window)
}

/// Checks the surroundings until the recording ends. A change takes effect at once, without
/// waiting for the UI thread or the disk. `unselected` is kept up to date with the window that
/// the user could add.
fn guard(
    live: Arc<LiveRecording>,
    windows: Windows,
    unselected: Arc<Mutex<Option<u32>>>,
    mut check: Check,
    waiting: Waiting,
    cx: &App,
) -> Task<()> {
    let executor = cx.background_executor().clone();
    cx.background_spawn(async move {
        while live.status(executor.now()).state.is_active() {
            let from = executor.now();
            let checked = check();
            let now = executor.now();
            let mut has_changed = live.check(checked.surroundings, now);
            *lock(&unselected) = checked.unselected;
            // A press that made the window active has to be known first. It says so itself.
            if waiting().is_none()
                && let Some(active) = checked.active
                && let Some(window) = windows.context(active.id, active.title)
                && let Some(during) = live.interval()
            {
                // If there is no room, that is marked, and the next check tries again.
                has_changed |= live.enter(during, &window, from, now).unwrap_or(true);
            }
            if has_changed {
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

/// Offers to record the window in use as well.
fn offer(recorder: &Entity<Recorder>, cx: &App) -> Option<Div> {
    let this = recorder.read(cx);
    let not_added = this.not_added.clone();
    let id = this.offered;
    if id.is_none() && not_added.is_none() {
        return None;
    }
    let target = recorder.clone();
    let button = id.map(|id| {
        div().flex().child(
            ui::primary_button("add-window", "Add this window", cx, move |_, _, cx| {
                target.update(cx, |recorder, cx| recorder.add_window(id, cx));
            })
            .debug_selector(|| "add-window".into()),
        )
    });
    // One or the other, so that both fit in the panel.
    let about = id.filter(|_| not_added.is_none()).map(|_| {
        text!(
            id = "offer",
            "The window you just went to belongs to an app you are recording, but you did not \
             choose it. Nothing in it has been captured."
        )
    });
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(about)
            .children(not_added.map(|reason| text!(id = "not-added", reason)))
            .children(button),
    )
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
        let used = recorder.status.window.as_ref().map(|used| used.number);
        let windows = recorder.windows.all().into_iter().enumerate();
        let windows = windows.map(|(index, window)| {
            let number = index + 1;
            let (app, title) = (&window.app.name, ui::window_title(&window));
            let last = if used.is_some_and(|used| used as usize == number) {
                " (used last)"
            } else {
                ""
            };
            text!(
                id = ("window", index),
                format!("{number}. {app}: {title}{last}")
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(ui::heading("title", 1, recorder.name.clone()))
            .child(state(recorder.status.state, cx))
            .children(explanation(recorder).map(|text| text.max_w(px(640.))))
            .children(offer(&self.recorder, cx).map(|offer| offer.max_w(px(640.))))
            .child(
                div()
                    .child(
                        div()
                            .text_color(muted)
                            .child(text!("Windows being recorded")),
                    )
                    .children(windows),
            )
            .child(figures(&recorder.status, cx))
            .child(controls(&self.recorder, &self.toggle_focus, cx))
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
            focus_handle,
            toggle_focus: cx.focus_handle().tab_stop(true),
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
        let (app, title) = recorder.current();
        content
            .child(state(recorder.status.state, cx))
            .children(explanation(recorder))
            .children(offer(&self.recorder, cx))
            .child(
                div()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .child(text!(id = "app", app)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(colors.muted)
                            .child(text!(id = "title", title)),
                    ),
            )
            .child(figures(&recorder.status, cx))
            .child(controls(&self.recorder, &self.toggle_focus, cx))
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
