//! One opened demonstration.

use std::sync::Arc;

use demonstral_engine::{
    Action, Event, Image, Incomplete, IncompleteCause, Interruption, LabelSource, NoImage,
    SecureFieldCheck, SessionState, Target, WindowContext, role_name,
};
use demonstral_platform::AppWindow;
use demonstral_storage::{LiveRecording, MissingAsset, Result, Session, SessionId};
use gpui::{
    AnyElement, Context, Div, Entity, EventEmitter, Role, Task, Window, div, prelude::*, px, text,
};

use crate::{
    library::recording_availability,
    setup::{Setup, Started},
    system::Services,
    theme::{self, TOKENS},
    ui,
};

pub enum SessionViewEvent {
    Closed,
    /// The user started recording this session.
    Started {
        name: String,
        windows: Vec<AppWindow>,
        live: Arc<LiveRecording>,
    },
}

pub struct SessionView {
    /// `None` until loading finishes.
    session: Option<Result<Session>>,
    /// Present until recording starts.
    setup: Option<Entity<Setup>>,
    _load: Task<()>,
}

impl EventEmitter<SessionViewEvent> for SessionView {}

impl SessionView {
    pub fn new(services: Services, id: SessionId, cx: &mut Context<Self>) -> Self {
        let store = services.store.clone();
        let load = cx.background_spawn(async move { store.open(id) });
        Self {
            session: None,
            setup: None,
            _load: cx.spawn(async move |this, cx| {
                let session = load.await;
                this.update(cx, |this, cx| {
                    if let Ok(session) = &session
                        && let state @ (SessionState::Draft | SessionState::Ready) =
                            session.summary.state
                    {
                        let is_ready = state == SessionState::Ready;
                        let setup = cx.new(|cx| Setup::new(services, id, is_ready, cx));
                        // The state is shown above it.
                        cx.observe(&setup, |_, _, cx| cx.notify()).detach();
                        let name = session.summary.name.clone();
                        cx.subscribe(&setup, move |_, _, started: &Started, cx| {
                            cx.emit(SessionViewEvent::Started {
                                name: name.clone(),
                                windows: started.windows.clone(),
                                live: started.live.clone(),
                            });
                        })
                        .detach();
                        this.setup = Some(setup);
                    }
                    this.session = Some(session);
                    cx.notify();
                })
                .ok();
            }),
        }
    }

    fn session(&self, session: &Session, cx: &Context<Self>) -> Div {
        let colors = theme::colors(cx);
        let details = format!(
            "{} · {}",
            ui::format_time(session.modified),
            ui::format_size(session.size)
        );
        let goal = session.workflow.goal.clone();
        let state = match &self.setup {
            Some(setup) if setup.read(cx).is_ready() => SessionState::Ready,
            Some(_) => SessionState::Draft,
            None => session.summary.state,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(ui::heading("title", 1, session.summary.name.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(12.))
                            .child(text!(ui::state_label(state)))
                            .child(
                                div()
                                    .font_family(TOKENS.font.mono.family.clone())
                                    .text_color(colors.muted)
                                    .child(text!(details)),
                            ),
                    ),
            )
            .children(
                problems(session)
                    .into_iter()
                    .enumerate()
                    .map(|(index, (lead, message))| {
                        ui::notice(("problem", index), lead, message, cx)
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(ui::heading("goal", 2, "Goal"))
                    .child(match goal {
                        Some(goal) => div().child(text!(goal)),
                        None => div()
                            .text_color(colors.muted)
                            .child(text!("Not specified yet.")),
                    }),
            )
            .child(match &self.setup {
                Some(setup) => setup.clone().into_any_element(),
                None => div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(ui::heading("steps", 2, "Steps"))
                    .child(steps(session, cx))
                    .into_any_element(),
            })
    }
}

/// The steps, with changes to the recording itself in between.
fn steps(session: &Session, cx: &Context<SessionView>) -> Div {
    let colors = theme::colors(cx);
    let steps = session.workflow.steps();
    let events = &session.journal.events;
    let row =
        |key: (&'static str, usize), id: String, instruction: String, observed: Vec<String>| {
            div()
                .id(key)
                .role(Role::ListItem)
                .flex()
                .gap(px(16.))
                .py(px(12.))
                .border_t_1()
                .border_color(colors.border)
                .child(
                    div()
                        .flex_none()
                        .font_family(TOKENS.font.mono.family.clone())
                        .text_color(colors.muted)
                        .child(text!(id = "id", id)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(text!(id = "instruction", instruction))
                        .children(observed.into_iter().enumerate().map(|(index, line)| {
                            div()
                                .text_color(colors.muted)
                                .child(text!(id = ("observed", index), line))
                        })),
                )
        };
    let mut changes = events
        .iter()
        .filter(|event| !event.action.is_step())
        .enumerate()
        .peekable();
    let change = |(index, event): (usize, &Event)| {
        let text = event.action.instruction();
        row(
            ("change", index),
            event.id.to_string(),
            text,
            observed(event),
        )
        .debug_selector(move || format!("change-{index}"))
        .into_any_element()
    };
    let mut rows: Vec<AnyElement> = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        if let Some(first) = step.source_events.first() {
            while let Some(earlier) = changes.next_if(|(_, event)| event.id < *first) {
                rows.push(change(earlier));
            }
        }
        let sources = step.source_events.iter().filter_map(|id| {
            let index = events.binary_search_by_key(id, |event| event.id);
            Some(&events[index.ok()?])
        });
        rows.push(
            row(
                ("step", index),
                step.id.to_string(),
                step.instruction.clone(),
                sources.flat_map(observed).collect(),
            )
            .debug_selector(move || format!("step-{index}"))
            .into_any_element(),
        );
    }
    rows.extend(changes.map(change));

    let empty = steps.is_empty().then(|| {
        div()
            .max_w(px(640.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(no_steps().into_iter().enumerate().map(|(index, line)| {
                div()
                    .when(index > 0, |line| line.text_color(colors.muted))
                    .child(text!(id = ("empty", index), line))
            }))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .children(empty)
        .children((!rows.is_empty()).then(|| {
            div()
                .id("step-list")
                .role(Role::List)
                .aria_label("Steps")
                .children(rows)
        }))
}

/// What was recorded for a step: when, where, the target and the evidence.
fn observed(event: &Event) -> Vec<String> {
    let time = format!("At {}", ui::format_duration(event.at_ms));
    let place = |window: &WindowContext| {
        let title = window.title.as_deref().unwrap_or("Untitled window");
        format!("{}: {title}", window.app)
    };
    let click = match &event.action {
        Action::Click(click) => click,
        Action::WindowChange { window } => return vec![format!("{time} to {}", place(window))],
        Action::ScopeChange { added } => return vec![format!("{time}, {}", place(added))],
        Action::Checkpoint { .. } => return vec![time],
    };
    let mut lines = vec![format!("{time} in {}", place(&click.window))];
    match &click.target {
        Target::Accessibility {
            role,
            label,
            bounds,
        } => {
            let label = match label {
                Some(label) => {
                    let source = match label.source {
                        LabelSource::Title => "title",
                        LabelSource::Description => "description",
                    };
                    format!("“{}” (from its {source})", label.text)
                }
                None => "no label available".into(),
            };
            let bounds = match bounds {
                Some(bounds) => format!(
                    "{:.0} × {:.0} points at {:.0}, {:.0} in the window",
                    bounds.width, bounds.height, bounds.x, bounds.y
                ),
                None => "position unavailable".into(),
            };
            lines.push(format!(
                "Target from macOS Accessibility: {}, {label}, {bounds}",
                role_name(role)
            ));
        }
        Target::Fallback {
            at,
            secure_field_check: SecureFieldCheck::Unavailable,
        } => {
            lines.push(format!(
                "Fallback evidence: point {:.0}, {:.0} in the window. This does not identify \
                 the control.",
                at.x, at.y
            ));
            lines.push("Secure-field check unavailable".into());
        }
    }
    lines.push(describe_image("Before", &click.before));
    lines.push(describe_image("After", &click.after));
    lines
}

/// The image itself is not shown yet.
fn describe_image(name: &str, image: &Image) -> String {
    let (screenshot, note) = match image {
        Image::Unavailable(reason) => {
            return format!("{name} image unavailable: {}", no_image(*reason));
        }
        Image::Captured(screenshot) => (screenshot, ""),
        Image::DidNotSettle(screenshot) => (
            screenshot,
            ". Did not settle: this may not be the final result",
        ),
    };
    format!(
        "{name} image saved as {}: {} × {} pixels, taken at {}{note}",
        screenshot.asset,
        screenshot.width,
        screenshot.height,
        ui::format_duration(screenshot.taken_until_ms),
    )
}

fn no_image(reason: NoImage) -> &'static str {
    match reason {
        NoImage::NotSupported => "this version of Demonstral could not take screenshots",
        NoImage::SystemTooOld => "screenshots of a single window need macOS 14.2 or later",
        NoImage::Failed => "macOS did not provide a screenshot",
        NoImage::Busy => "too many images were still being saved",
        NoImage::NotInTime => "none was taken close enough to the click",
        NoImage::NextInteraction => "the next action came first",
        NoImage::Paused => "recording paused or was suspended first",
        NoImage::Stopped => "recording stopped first",
    }
}

fn describe_incomplete(part: &Incomplete) -> String {
    let (start, end) = (
        ui::format_duration(part.start_ms),
        ui::format_duration(part.end_ms),
    );
    let when = if start == end {
        format!("at {start}")
    } else {
        format!("from {start} to {end}")
    };
    let cause = match part.cause {
        IncompleteCause::QueueFull => "too much happened at once",
        IncompleteCause::ObserverStopped => "macOS stopped reporting mouse clicks",
        IncompleteCause::NotInTime => "recording paused or stopped before a click could be checked",
        IncompleteCause::CheckFailed => {
            "Demonstral could not check that a click was safe to record"
        }
    };
    format!("{when}, because {cause}")
}

/// What to say when there are no steps, and what to do about it.
fn no_steps() -> [String; 2] {
    [
        "This recording has no steps.".into(),
        format!(
            "There is nothing to review or export. {}",
            recording_availability()
        ),
    ]
}

/// Everything about the recording that is incomplete, as a heading and an explanation.
fn problems(session: &Session) -> Vec<(&'static str, String)> {
    let mut problems = Vec::new();
    if let Some(cause) = session.summary.interruption {
        let cause = match cause {
            Interruption::UnexpectedExit => {
                "Demonstral closed, or could no longer save, before the recording was stopped."
            }
            Interruption::StorageFailure => {
                "The recording stopped because it could not be saved. Check that the disk has \
                 free space."
            }
        };
        let mut message = format!(
            "{cause} Everything saved up to that point is here. Recording cannot be continued."
        );
        if session.journal.ignored_last_record {
            message.push_str(" The last entry was only partly written and has been left out.");
        }
        problems.push(("Recording interrupted", message));
    }
    if !session.journal.incomplete.is_empty() {
        let parts = session.journal.incomplete.iter();
        let list: Vec<_> = parts.map(describe_incomplete).collect();
        problems.push((
            "Recording incomplete",
            format!("Clicks may be missing {}.", list.join("; ")),
        ));
    }
    if !session.missing_assets.is_empty() {
        let list: Vec<_> = session
            .missing_assets
            .iter()
            .map(describe_missing)
            .collect();
        problems.push((
            "Screenshots missing",
            format!("Not found on disk: {}.", list.join("; ")),
        ));
    }
    problems
}

fn describe_missing(asset: &MissingAsset) -> String {
    if asset.used_by.is_empty() {
        return format!("{} (not used by any event)", asset.id);
    }
    let events: Vec<_> = asset.used_by.iter().map(ToString::to_string).collect();
    format!("{} (used by {})", asset.id, events.join(", "))
}

impl Render for SessionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.session {
            None => div(),
            Some(Ok(session)) => self.session(session, cx),
            Some(Err(error)) => div()
                .flex()
                .flex_col()
                .gap(px(24.))
                .child(ui::heading("title", 1, "Can't open this demonstration"))
                .child(ui::notice(
                    "problem",
                    "Nothing has been changed",
                    error.to_string(),
                    cx,
                )),
        };
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(24.))
            .child(
                ui::secondary_button(
                    "back",
                    "Back to library",
                    cx,
                    cx.listener(|_, _, _, cx| cx.emit(SessionViewEvent::Closed)),
                )
                .aria_keyshortcuts("Escape")
                .debug_selector(|| "back".into()),
            )
            .child(content.w_full())
    }
}

#[cfg(test)]
impl SessionView {
    /// Whether the session could be opened, once loading has finished.
    pub fn opened(&self) -> Option<bool> {
        self.session.as_ref().map(|session| session.is_ok())
    }

    /// The setup part of the screen, if recording has not started.
    pub fn setup(&self) -> Option<&Entity<Setup>> {
        self.setup.as_ref()
    }
}
