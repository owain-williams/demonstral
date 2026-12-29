//! The timeline below the panes: the recording in its own time, and playing it back. That only
//! chooses what the review shows. It changes nothing that was recorded, and does nothing in any
//! other app.

use std::{cell::Cell, rc::Rc, time::Duration};

use demonstral_engine::{
    Action, CapturedText, Event, Item, ItemKind, PauseReason, Position, SuspendReason, Target,
    Timeline, role_name,
};
use demonstral_model::{EventId, StepId};
use demonstral_storage::Session;
use gpui::{
    AccessibleAction, Animation, AnimationExt, AnyElement, App, BorderStyle, Bounds, Context, Div,
    FocusHandle, Focusable, FontWeight, KeyBinding, MouseButton, MouseDownEvent, PathBuilder,
    Pixels, Point, Rgba, Role, Stateful, Task, Toggled, Window, actions, canvas, div,
    ease_out_quint, fill, pattern_slash, point, prelude::*, px, quad, relative, size, text,
};

use super::{Field, Review, checkbox, evidence, mono, redaction};
use crate::{
    theme::{self, TOKENS},
    ui,
};

actions!(
    timeline,
    [
        PreviousItem,
        NextItem,
        SecondBack,
        SecondForward,
        ToStart,
        ToEnd,
        TogglePlayback
    ]
);

pub fn key_bindings() -> impl IntoIterator<Item = KeyBinding> {
    let track = Some("Timeline");
    [
        KeyBinding::new("left", PreviousItem, track),
        KeyBinding::new("right", NextItem, track),
        KeyBinding::new("shift-left", SecondBack, track),
        KeyBinding::new("shift-right", SecondForward, track),
        KeyBinding::new("home", ToStart, track),
        KeyBinding::new("end", ToEnd, track),
        KeyBinding::new("space", TogglePlayback, track),
    ]
}

/// How often playback moves on.
pub const TICK: Duration = Duration::from_millis(50);
/// The most time one tick makes up for, such as after the Mac was asleep.
const LONGEST_TICK: Duration = Duration::from_secs(1);

/// The upper part of the track has the events, the lower one the stretches.
const EVENTS: Pixels = px(26.);
const STRETCHES: Pixels = px(18.);
const TRACK: Pixels = px(44.);
const AXIS: Pixels = px(18.);
const LEGEND_LINE: Pixels = px(18.);
/// How far from a mark the pointer can be to choose it.
const REACH: Pixels = px(6.);
/// Stretches are never drawn narrower.
const NARROWEST: Pixels = px(4.);
/// Room at either end for what is drawn around a time.
const MARGIN: Pixels = px(8.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Speed {
    Half,
    Normal,
    Double,
    Quadruple,
}

impl Speed {
    const ALL: [Self; 4] = [Self::Half, Self::Normal, Self::Double, Self::Quadruple];

    fn factor(self) -> f64 {
        match self {
            Self::Half => 0.5,
            Self::Normal => 1.,
            Self::Double => 2.,
            Self::Quadruple => 4.,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Half => "0.5x",
            Self::Normal => "1x",
            Self::Double => "2x",
            Self::Quadruple => "4x",
        }
    }
}

enum Panel {
    Open,
    /// Still there until it has moved out of the way.
    Closing(#[expect(dead_code, reason = "dropping it cancels closing")] Task<()>),
    Closed,
}

pub(super) struct TimelineView {
    recorded: Timeline,
    was_interrupted: bool,
    position: Position,
    speed: Speed,
    skips_quiet: bool,
    playing: Option<Task<()>>,
    /// Time that was not used up yet, in milliseconds of the recording.
    left: f64,
    is_scrubbing: bool,
    panel: Panel,
    /// How often the panel was opened or closed, to animate each time anew.
    toggled: usize,
    /// Where the track is on screen, without the room at its ends.
    track: Rc<Cell<Bounds<Pixels>>>,
    track_focus: FocusHandle,
    skip_focus: FocusHandle,
    /// Around everything here.
    pub(super) focus: FocusHandle,
}

impl TimelineView {
    pub(super) fn new(session: &Session, cx: &App) -> Self {
        let recorded = recorded(session);
        Self {
            recorded,
            was_interrupted: session.summary.interruption.is_some(),
            position: Position::default(),
            speed: Speed::Normal,
            skips_quiet: false,
            playing: None,
            left: 0.,
            is_scrubbing: false,
            panel: Panel::Open,
            toggled: 0,
            track: Rc::default(),
            track_focus: cx.focus_handle().tab_stop(true),
            skip_focus: cx.focus_handle().tab_stop(true),
            focus: cx.focus_handle(),
        }
    }

    pub(super) fn is_playing(&self) -> bool {
        self.playing.is_some()
    }

    pub(super) fn pause(&mut self) {
        self.playing = None;
        self.left = 0.;
    }

    /// Where a time is on the track, from 0 to 1.
    fn fraction(&self, ms: u64) -> f32 {
        // A recording that ended at once still has a beginning.
        (ms as f64 / self.recorded.end_ms().max(1) as f64) as f32
    }

    /// What is at a place on screen. Exactly there only the time matters, unless something is
    /// close enough to be meant.
    fn hit(&self, at: Point<Pixels>) -> Position {
        let track = self.track.get();
        let place = |ms| track.left() + track.size.width * self.fraction(ms);
        let time = self.time_at(at);
        let items = self.recorded.items().iter().enumerate();
        if at.y < track.top() + EVENTS {
            let nearest = items
                .filter(|(_, item)| matches!(item.kind, ItemKind::Event(_)))
                .map(|(index, item)| {
                    let nearest = at.x.clamp(place(item.start_ms), place(item.end_ms));
                    (index, (at.x - nearest).abs())
                })
                .min_by(|(_, a), (_, b)| f32::from(*a).total_cmp(&f32::from(*b)));
            return match nearest {
                Some((index, distance)) if distance <= REACH => self.recorded.start_of(index),
                _ => self.recorded.at(time),
            };
        }
        // Of those on top of each other, the shortest: the others can be reached beside it.
        let stretch = items
            .filter(|(_, item)| !matches!(item.kind, ItemKind::Event(_)))
            .filter(|(_, item)| {
                let start = place(item.start_ms);
                let end = place(item.end_ms).max(start + NARROWEST);
                (start - px(2.)..=end + px(2.)).contains(&at.x)
            })
            .min_by_key(|(_, item)| item.end_ms - item.start_ms);
        match stretch {
            Some((index, item)) => Position {
                ms: time.clamp(item.start_ms, item.end_ms),
                item: Some(index),
            },
            None => self.recorded.at(time),
        }
    }

    fn time_at(&self, at: Point<Pixels>) -> u64 {
        let track = self.track.get();
        let fraction = (at.x - track.left()) / track.size.width.max(px(1.));
        (f64::from(fraction.clamp(0., 1.)) * self.recorded.end_ms() as f64).round() as u64
    }
}

fn recorded(session: &Session) -> Timeline {
    let journal = &session.journal;
    Timeline::new(&journal.lifecycle, &journal.events, &journal.incomplete)
}

// What the user does.
impl Review {
    /// Reads the recorded events again after some of them were removed.
    pub(super) fn events_removed(&mut self) {
        self.timeline.pause();
        self.timeline.recorded = recorded(&self.session);
        self.timeline.position = self.timeline.recorded.at(self.timeline.position.ms);
    }

    /// Moves to where the selected step begins in the recording. A step that a person added is
    /// nowhere in it, so nothing moves then.
    pub(super) fn go_to_selected(&mut self) {
        let recorded = &self.timeline.recorded;
        let starts = self.selected().into_iter().flat_map(|(_, step)| {
            let events = step.source_events.iter();
            events.filter_map(|event| recorded.start_of_event(*event))
        });
        if let Some(start) = starts.min_by_key(|start| (start.ms, start.item)) {
            self.timeline.position = start;
        }
    }

    /// The same, unless it is at one of the step's events already.
    pub(super) fn stay_with_selected(&mut self) {
        let event = self.timeline.recorded.event_at(self.timeline.position);
        let is_there = self.selected().is_some_and(|(_, step)| {
            event.is_some_and(|event| step.source_events.contains(&event))
        });
        if !is_there {
            self.go_to_selected();
        }
    }

    fn step_of(&self, event: EventId) -> Option<StepId> {
        let mut steps = self.session.workflow.steps().iter();
        Some(steps.find(|step| step.source_events.contains(&event))?.id)
    }

    /// Shows a moment of the recording and the step that belongs to it: the last one that had
    /// begun, or the first. Returns whether that was possible.
    fn go_to(&mut self, position: Position, cx: &mut Context<Self>) -> bool {
        let recorded = &self.timeline.recorded;
        let event = recorded.event_at(position).or(recorded.first_event());
        if let Some(step) = event.and_then(|event| self.step_of(event))
            && !self.show_step(step, cx)
        {
            return false;
        }
        self.timeline.position = position;
        cx.notify();
        true
    }

    /// The user goes to a moment, which ends playing.
    fn scrub(&mut self, position: Position, cx: &mut Context<Self>) {
        self.timeline.pause();
        self.go_to(position, cx);
    }

    fn move_by(&mut self, go: fn(&Timeline, Position) -> Position, cx: &mut Context<Self>) {
        let position = go(&self.timeline.recorded, self.timeline.position);
        self.scrub(position, cx);
    }

    /// Why nothing can be played now.
    fn cannot_play(&self) -> Option<&'static str> {
        if !self.timeline.recorded.has_events() {
            Some("There are no recorded steps to play.")
        } else if self.is_on_image() || self.text_edit.is_some() {
            Some("Finish or cancel what you are changing in the evidence before playing.")
        } else {
            None
        }
    }

    pub(super) fn toggle_playback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.timeline.is_playing() {
            self.timeline.pause();
            return;
        }
        if self.cannot_play().is_some() {
            return;
        }
        let from = self.timeline.position;
        let from = if self.timeline.recorded.is_over(from) {
            Position::default()
        } else {
            from
        };
        if !self.go_to(from, cx) {
            return;
        }
        self.timeline.left = 0.;
        self.timeline.playing = Some(cx.spawn_in(window, async move |this, cx| {
            let executor = cx.background_executor().clone();
            let mut last = executor.now();
            loop {
                executor.timer(TICK).await;
                let now = executor.now();
                let passed = now.duration_since(last);
                last = now;
                let goes_on =
                    this.update_in(cx, |this, window, cx| this.play_on(passed, window, cx));
                if !matches!(goes_on, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// Returns whether there is more to play.
    fn play_on(&mut self, passed: Duration, window: &Window, cx: &mut Context<Self>) -> bool {
        // Another step would take the place of what the user is working on.
        let is_busy = self.cannot_play().is_some()
            || self.is_export_open()
            || self.focused_place(window, cx).is_some()
            || self.editor.as_ref().is_some_and(|editor| {
                let mut fields = Field::ALL.into_iter().map(|field| editor.input(field));
                fields.any(|input| input.focus_handle(cx).is_focused(window))
            });
        let timeline = &mut self.timeline;
        let mut goes_on = !is_busy;
        if goes_on {
            let passed = passed.min(LONGEST_TICK).as_secs_f64() * 1000.;
            let budget = timeline.left + passed * timeline.speed.factor();
            let (position, left) =
                timeline
                    .recorded
                    .play(timeline.position, budget, timeline.skips_quiet);
            timeline.left = left;
            let is_over = timeline.recorded.is_over(position);
            goes_on = self.go_to(position, cx) && !is_over;
        }
        if !goes_on {
            self.timeline.pause();
            cx.notify();
        }
        goes_on
    }

    fn toggle_timeline(&mut self, cx: &mut Context<Self>) {
        // Read each time, because it can be changed while the app is open. GPUI then shows the
        // end of an animation at once.
        cx.set_reduce_motion(self.system.reduces_motion());
        self.timeline.toggled += 1;
        self.timeline.is_scrubbing = false;
        self.timeline.panel = match self.timeline.panel {
            Panel::Open if cx.reduce_motion() => Panel::Closed,
            Panel::Open => Panel::Closing(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(theme::panel_motion()).await;
                this.update(cx, |this, cx| {
                    this.timeline.panel = Panel::Closed;
                    cx.notify();
                })
                .ok();
            })),
            Panel::Closing(_) | Panel::Closed => Panel::Open,
        };
        cx.notify();
    }
}

/// What a mark for an event looks like. The shapes differ, not only their colours.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Step,
    Checkpoint,
    /// Another window is used or recorded from here on.
    Window,
    Incomplete,
    Idle,
    Pause,
    Missed,
    Interrupted,
}

impl Shape {
    fn of(item: &ItemKind, event: Option<&Event>) -> Self {
        match item {
            ItemKind::Event(_) => match event.map(|event| &event.action) {
                Some(Action::Checkpoint(_)) => Self::Checkpoint,
                Some(Action::WindowChange(_) | Action::ScopeChange(_)) => Self::Window,
                _ => Self::Step,
            },
            ItemKind::Idle => Self::Idle,
            ItemKind::Pause(_) => Self::Pause,
            ItemKind::Incomplete(_) => Self::Missed,
        }
    }

    /// In the order of the legend.
    const ALL: [Self; 8] = [
        Self::Step,
        Self::Checkpoint,
        Self::Window,
        Self::Incomplete,
        Self::Idle,
        Self::Pause,
        Self::Missed,
        Self::Interrupted,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Step => "Step",
            Self::Checkpoint => "Checkpoint",
            Self::Window => "Window or scope change",
            Self::Incomplete => "Incomplete evidence",
            Self::Idle => "Idle",
            Self::Pause => "Paused or suspended",
            Self::Missed => "May have missed something",
            Self::Interrupted => "Interrupted",
        }
    }

    fn selector(self) -> &'static str {
        match self {
            Self::Step => "legend-step",
            Self::Checkpoint => "legend-checkpoint",
            Self::Window => "legend-window",
            Self::Incomplete => "legend-incomplete",
            Self::Idle => "legend-idle",
            Self::Pause => "legend-pause",
            Self::Missed => "legend-missed",
            Self::Interrupted => "legend-interrupted",
        }
    }
}

/// Something to paint, from and to a fraction of the track.
#[derive(Clone, Copy)]
struct Painted {
    shape: Shape,
    from: f32,
    to: f32,
    is_selected: bool,
}

#[derive(Clone, Copy)]
struct Colors {
    mark: Rgba,
    selected: Rgba,
    muted: Rgba,
    warning: Rgba,
}

/// Paints a mark into `area`, which has the height it should get.
fn paint(
    shape: Shape,
    area: Bounds<Pixels>,
    is_selected: bool,
    colors: Colors,
    window: &mut Window,
) {
    let color = if is_selected {
        colors.selected
    } else {
        colors.mark
    };
    let polygon = |corners: &[Point<Pixels>], color: Rgba, window: &mut Window| {
        let mut path = PathBuilder::fill();
        path.add_polygon(corners, true);
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    };
    let center = area.center();
    match shape {
        Shape::Step => {
            window.paint_quad(quad(area, px(2.), color, px(0.), color, BorderStyle::Solid))
        }
        Shape::Checkpoint => {
            let half = px(6.);
            let corners = [
                point(center.x, center.y - half),
                point(center.x + half, center.y),
                point(center.x, center.y + half),
                point(center.x - half, center.y),
            ];
            polygon(&corners, color, window);
        }
        Shape::Window => {
            let square = Bounds::centered_at(center, size(px(10.), px(10.)));
            let inside = gpui::transparent_black();
            window.paint_quad(quad(
                square,
                px(2.),
                inside,
                px(2.),
                color,
                BorderStyle::Solid,
            ));
        }
        Shape::Incomplete => {
            let corners = [
                point(center.x - px(4.), area.top()),
                point(center.x + px(4.), area.top()),
                point(center.x, area.top() + px(6.)),
            ];
            polygon(&corners, colors.warning, window);
        }
        Shape::Idle => window.paint_quad(quad(
            area,
            px(2.),
            gpui::transparent_black(),
            px(1.),
            colors.muted,
            BorderStyle::Dashed,
        )),
        Shape::Pause => window.paint_quad(quad(
            area,
            px(2.),
            theme::status_colors().draft,
            px(0.),
            colors.muted,
            BorderStyle::Solid,
        )),
        Shape::Missed => window.paint_quad(quad(
            area,
            px(2.),
            pattern_slash(colors.warning, 2., 3.),
            px(1.),
            colors.warning,
            BorderStyle::Solid,
        )),
        Shape::Interrupted => window.paint_quad(fill(area, colors.warning)),
    }
}

/// Seconds between the times below the track, so that there is room for each.
fn axis_step(end_ms: u64, width: Pixels) -> u64 {
    const STEPS: [u64; 13] = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600];
    let most = (width / px(80.)).max(1.) as u64;
    let fits = |step: &u64| end_ms / 1000 / step <= most;
    // For recordings of many hours, whole hours.
    let hours = (end_ms / 3_600_000).div_ceil(most).max(1) * 3600;
    STEPS.into_iter().find(fits).unwrap_or(hours)
}

/// Why recording was not going on. Says nothing about what was used meanwhile.
fn pause_reason(reason: PauseReason) -> &'static str {
    match reason {
        PauseReason::Manual => "Paused by you",
        PauseReason::Suspended(reason) => match reason {
            SuspendReason::OutsideScope => "Suspended, because another window was active",
            SuspendReason::UnknownWindow => {
                "Suspended, because a menu or window may not have belonged to a chosen window"
            }
            SuspendReason::PermissionLost => "Suspended, because a macOS permission was off",
            SuspendReason::WindowClosed => "Suspended, because the recorded window closed",
            SuspendReason::SecureField => "Suspended, because a password field was in use",
            SuspendReason::SecureInput => "Suspended, because secure keyboard entry was on",
            SuspendReason::PolicyUnavailable => {
                "Suspended, because it could not be checked that recording was safe"
            }
        },
    }
}

/// Such as "Click, “Approve”".
fn describe(event: &Event) -> String {
    let action = evidence::action_name(&event.action);
    let what = match (&event.action, event.text(CapturedText::Label)) {
        (_, Some(label)) => Some(format!("“{}”", label.replace(['\n', '\r'], " "))),
        (Action::WindowChange(_) | Action::ScopeChange(_), None) => {
            event.text(CapturedText::App).map(str::to_owned)
        }
        (action, None) => action.target().map(|target| match target {
            Target::Accessibility { role, .. } => format!("unlabelled {}", role_name(role)),
            Target::Fallback { .. } => "unidentified control".into(),
        }),
    };
    match what {
        Some(what) => format!("{action}, {what}"),
        None => action.into(),
    }
}

fn span(item: &Item) -> String {
    let (start, end) = (item.start_ms, item.end_ms);
    if start == end {
        return ui::format_moment(start);
    }
    format!("{} to {}", ui::format_moment(start), ui::format_moment(end))
}

// What is on screen.
impl Review {
    fn event(&self, id: EventId) -> Option<&Event> {
        let events = &self.session.journal.events;
        let index = events.binary_search_by_key(&id, |event| event.id).ok()?;
        Some(&events[index])
    }

    fn incomplete_evidence(&self, event: &Event) -> Option<String> {
        let missing = &self.session.missing_assets;
        let is_missing = |id| missing.iter().any(|asset| asset.id == id);
        evidence::incomplete(event, is_missing)
    }

    /// What the recording was doing at the current position.
    fn moment(&self) -> String {
        let timeline = &self.timeline;
        let Position { ms, item } = timeline.position;
        let items = timeline.recorded.items();
        let mut said = Vec::new();
        if let Some(id) = timeline.recorded.event_at(timeline.position)
            && let Some(event) = self.event(id)
        {
            let step = self.step_of(id).map(|step| step.to_string());
            let step = step.unwrap_or_else(|| id.to_string());
            let end = event.action.end_ms().unwrap_or(event.at_ms);
            let what = describe(event);
            let is_now = item.is_some_and(|item| items[item].kind == ItemKind::Event(id))
                && ms <= end.max(event.at_ms);
            let at = ui::format_moment(event.at_ms);
            said.push(if is_now {
                format!("{step}: {what}")
            } else {
                format!("After {step}: {what}, at {at}")
            });
            said.extend(self.incomplete_evidence(event));
        } else if !timeline.recorded.has_events() {
            said.push("No recorded steps".into());
        } else {
            said.push("Before the first recorded step".into());
        }
        // Including what the position is not about, such as input that was missed during a drag.
        let around = items.iter().enumerate();
        for (index, item_) in around.filter(|(index, at)| item == Some(*index) || at.contains(ms)) {
            let length = ui::format_duration(item_.end_ms - item_.start_ms);
            said.push(match item_.kind {
                ItemKind::Event(_) => continue,
                // It begins with the event, which is what is shown.
                ItemKind::Idle if item != Some(index) => continue,
                ItemKind::Idle => {
                    format!(
                        "Idle: no interaction recorded for {length}, {}",
                        span(item_)
                    )
                }
                ItemKind::Pause(reason) => {
                    format!("{} for {length}, {}", pause_reason(reason), span(item_))
                }
                ItemKind::Incomplete(cause) => format!(
                    "Interactions may be missing, because {}, {}",
                    ui::incomplete_cause(cause),
                    span(item_)
                ),
            });
        }
        if timeline.was_interrupted && ms >= timeline.recorded.end_ms() {
            said.push("Recording was interrupted here. What came after is not known".into());
        }
        said.join(". ") + "."
    }

    /// The whole panel, which is `width` wide.
    pub(super) fn timeline(&self, width: Pixels, cx: &Context<Self>) -> Div {
        let colors = theme::colors(cx);
        let timeline = &self.timeline;
        let inner = width - px(2. * 13.) - MARGIN * 2.;
        let is_open = matches!(timeline.panel, Panel::Open);
        let moment = self.moment();
        let position = format!(
            "{} of {}",
            ui::format_moment(timeline.position.ms),
            ui::format_moment(timeline.recorded.end_ms())
        );
        let readout = div()
            .debug_selector(|| "timeline-readout".into())
            .flex()
            .flex_wrap()
            .gap_x(px(12.))
            .text_size(px(TOKENS.type_size.caption))
            .child(mono(cx).flex_none().child(text!(id = "position", position)))
            .child(
                div()
                    .max_w_full()
                    .child(text!(id = "moment", moment.clone())),
            );
        let panel = div()
            .track_focus(&timeline.focus)
            .debug_selector(|| "pane-timeline".into())
            .flex_none()
            .w_full()
            .px(px(12.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(px(TOKENS.radius.panel))
            .child(self.playback_controls(is_open, cx));
        // The readout is last, because it can need more lines for one step than for another, and
        // the track must not move while it is used.
        if matches!(timeline.panel, Panel::Closed) {
            return panel.child(readout);
        }
        // All seven kinds need about 900 points.
        let legend_lines = (px(900.) / inner.max(px(1.))).ceil().max(1.);
        let height = TRACK + AXIS + LEGEND_LINE * legend_lines;
        let painted = self.painted();
        let there: Vec<_> = painted.iter().map(|mark| mark.shape).collect();
        let body = div()
            .debug_selector(|| "timeline-body".into())
            .flex_none()
            .h(height)
            .overflow_hidden()
            .child(self.track(inner, moment, painted, cx))
            .child(self.axis(inner, cx))
            .child(self.legend(&there, cx));
        if timeline.toggled == 0 {
            // It was there from the start.
            return panel.child(body).child(readout);
        }
        let motion = Animation::new(theme::panel_motion()).with_easing(ease_out_quint());
        let body = body.with_animation(
            ("timeline-motion", timeline.toggled),
            motion,
            move |body, done| body.h(height * if is_open { done } else { 1. - done }),
        );
        panel.child(body).child(readout)
    }

    fn playback_controls(&self, is_open: bool, cx: &Context<Self>) -> Div {
        let colors = theme::colors(cx);
        let timeline = &self.timeline;
        let cannot_play = self.cannot_play();
        let play = if cannot_play.is_some() {
            ui::unavailable_button("play", "Play", cx)
        } else {
            let label = if timeline.is_playing() {
                "Pause"
            } else {
                "Play"
            };
            let toggle = cx.listener(|this, _, window, cx| this.toggle_playback(window, cx));
            ui::secondary_button("play", label, cx, toggle)
                .aria_label(format!("{label} the recording for review"))
                .debug_selector(|| "play".into())
        };
        let speeds = Speed::ALL.map(|speed| {
            let is_current = speed == timeline.speed;
            let label = speed.label();
            let choose = cx.listener(move |this: &mut Self, _, _, cx| {
                this.timeline.speed = speed;
                cx.notify();
            });
            let shown = if is_current {
                format!("✓ {label}")
            } else {
                label.into()
            };
            redaction::small(ui::secondary_button(label, shown, cx, choose))
                .role(Role::RadioButton)
                .aria_label(label)
                .aria_toggled(if is_current {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .when(is_current, |button| {
                    button
                        .bg(colors.selected_background)
                        .border_color(colors.link)
                        .font_weight(FontWeight::BOLD)
                })
                .debug_selector(move || format!("speed-{label}"))
        });
        let speeds = div()
            .id("speed")
            .role(Role::RadioGroup)
            .aria_label("Playback speed")
            .flex()
            .gap(px(4.))
            .children(speeds);
        let skip = checkbox(
            "skip-idle",
            "Skip idle gaps and pauses",
            timeline.skips_quiet,
            &timeline.skip_focus,
            cx,
            cx.listener(|this: &mut Self, _, _, cx| {
                this.timeline.skips_quiet = !this.timeline.skips_quiet;
                cx.notify();
            }),
        )
        .py(px(0.));
        let toggle = redaction::small(ui::secondary_button(
            "toggle-timeline",
            if is_open {
                "Hide timeline"
            } else {
                "Show timeline"
            },
            cx,
            cx.listener(|this, _, _, cx| this.toggle_timeline(cx)),
        ))
        .self_center()
        .aria_expanded(is_open)
        .debug_selector(|| "toggle-timeline".into());
        let note = cannot_play.unwrap_or("Only shows the recording. Nothing is done in any app.");
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(16.))
            .gap_y(px(4.))
            .child(
                // As wide for either label, so that starting to play moves nothing.
                redaction::small(play)
                    .self_center()
                    .w(px(72.))
                    .flex()
                    .justify_center(),
            )
            .child(speeds)
            .child(skip)
            .child(
                div()
                    .debug_selector(|| "playback-label".into())
                    .flex_1()
                    .min_w(px(200.))
                    .flex()
                    .flex_wrap()
                    .gap_x(px(8.))
                    .text_size(px(TOKENS.type_size.caption))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(text!(id = "review-playback", "Review playback")),
                    )
                    .child(
                        div()
                            .text_color(colors.muted)
                            .child(text!(id = "playback-note", note)),
                    ),
            )
            .child(toggle)
    }

    /// Everything to paint: stretches first, and what is selected last, on top.
    fn painted(&self) -> Vec<Painted> {
        let timeline = &self.timeline;
        let selected = self.selected().map(|(_, step)| &step.source_events[..]);
        let mut painted = Vec::new();
        for item in timeline.recorded.items() {
            let event = match item.kind {
                ItemKind::Event(id) => self.event(id),
                _ => None,
            };
            let mark = Painted {
                shape: Shape::of(&item.kind, event),
                from: timeline.fraction(item.start_ms),
                to: timeline.fraction(item.end_ms),
                is_selected: event.is_some_and(|event| {
                    selected.is_some_and(|selected| selected.contains(&event.id))
                }),
            };
            painted.push(mark);
            if event.is_some_and(|event| self.incomplete_evidence(event).is_some()) {
                painted.push(Painted {
                    shape: Shape::Incomplete,
                    to: mark.from,
                    ..mark
                });
            }
        }
        if timeline.was_interrupted {
            painted.push(Painted {
                shape: Shape::Interrupted,
                from: 1.,
                to: 1.,
                is_selected: false,
            });
        }
        painted.sort_by_key(|mark| {
            let is_missed = mark.shape == Shape::Missed;
            (mark.is_selected, is_missed)
        });
        painted
    }

    fn track(
        &self,
        width: Pixels,
        moment: String,
        painted: Vec<Painted>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = theme::colors(cx);
        let timeline = &self.timeline;
        let used = Colors {
            mark: colors.foreground,
            selected: colors.link,
            muted: colors.muted,
            warning: warning(cx),
        };
        let playhead = timeline.fraction(timeline.position.ms);
        let (head, line, border) = (colors.primary, colors.foreground, colors.border);
        let picture = canvas(
            |_, _, _| (),
            move |track, (), window, _| {
                let base = Bounds::new(
                    point(track.left(), track.top() + EVENTS - px(1.)),
                    size(track.size.width, px(1.)),
                );
                window.paint_quad(fill(base, border));
                for mark in painted {
                    let start = track.left() + track.size.width * mark.from;
                    let length = track.size.width * (mark.to - mark.from);
                    let (top, height) = (track.top(), track.size.height);
                    let around = |half: Pixels, y: Pixels, height: Pixels| {
                        Bounds::new(
                            point(start - half, top + y),
                            size(length + half * 2., height),
                        )
                    };
                    let area = match mark.shape {
                        Shape::Step if mark.is_selected => around(px(3.), px(7.), px(18.)),
                        Shape::Step => around(px(2.), px(11.), px(12.)),
                        Shape::Checkpoint | Shape::Window => around(px(0.), px(11.), px(12.)),
                        Shape::Incomplete => around(px(0.), px(0.), px(6.)),
                        Shape::Idle | Shape::Pause | Shape::Missed => Bounds::new(
                            point(start, top + EVENTS),
                            size(length.max(NARROWEST), STRETCHES),
                        ),
                        Shape::Interrupted => around(px(2.), px(0.), height),
                    };
                    paint(mark.shape, area, mark.is_selected, used, window);
                }
                let at = track.left() + track.size.width * playhead;
                let playhead = Bounds::new(
                    point(at - px(1.), track.top()),
                    size(px(2.), track.size.height),
                );
                window.paint_quad(fill(playhead, line));
                let knob =
                    Bounds::centered_at(point(at, track.bottom() - px(1.)), size(px(10.), px(10.)));
                window.paint_quad(quad(knob, px(5.), head, px(2.), line, BorderStyle::Solid));
            },
        );
        let labels = timeline.recorded.items().iter().filter_map(|item| {
            let share = timeline.fraction(item.end_ms) - timeline.fraction(item.start_ms);
            let length = ui::format_duration(item.end_ms - item.start_ms);
            let (name, room, color) = match item.kind {
                ItemKind::Idle => ("Idle", px(64.), colors.muted),
                ItemKind::Pause(PauseReason::Manual) => ("Paused", px(84.), theme::on_status()),
                ItemKind::Pause(PauseReason::Suspended(_)) => {
                    ("Suspended", px(108.), theme::on_status())
                }
                ItemKind::Event(_) | ItemKind::Incomplete(_) => return None,
            };
            // The legend and the line below say what the others are.
            (width * share >= room).then(|| {
                div()
                    .absolute()
                    .left(relative(timeline.fraction(item.start_ms)))
                    .w(relative(share))
                    .top(EVENTS)
                    .h(STRETCHES)
                    .px(px(6.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(TOKENS.type_size.caption))
                    .line_height(STRETCHES)
                    .text_color(color)
                    .child(format!("{name} {length}"))
            })
        });
        let tracker = redaction::pointer_tracker(
            timeline.track.clone(),
            |this, at, _, cx| {
                if this.timeline.is_scrubbing {
                    let time = this.timeline.time_at(at);
                    this.scrub(this.timeline.recorded.at(time), cx);
                }
            },
            |this, _, _| this.timeline.is_scrubbing = false,
            cx,
        );
        let ring = ui::inner_focus_ring(cx);
        div()
            .id("timeline-track")
            .role(Role::Slider)
            .aria_label("Recording timeline")
            .aria_value(format!(
                "{}. {moment}",
                ui::format_moment(timeline.position.ms)
            ))
            .aria_numeric_value(timeline.position.ms as f64 / 1000.)
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(timeline.recorded.end_ms() as f64 / 1000.)
            // What VoiceOver does to a slider. As with the arrow keys, that is one recorded item.
            .on_a11y_action(AccessibleAction::Increment, {
                let this = cx.entity();
                move |_, _, cx| this.update(cx, |this, cx| this.move_by(Timeline::next, cx))
            })
            .on_a11y_action(AccessibleAction::Decrement, {
                let this = cx.entity();
                move |_, _, cx| this.update(cx, |this, cx| this.move_by(Timeline::previous, cx))
            })
            .debug_selector(|| "timeline-track".into())
            .key_context("Timeline")
            .track_focus(&timeline.track_focus)
            .h(TRACK)
            .px(MARGIN)
            .rounded(px(TOKENS.radius.control))
            // Inside, because what is around it cuts off the rest.
            .focus(move |style| style.shadow(ring).bg(colors.selected_background))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.timeline.is_scrubbing = true;
                    let position = this.timeline.hit(event.position);
                    this.scrub(position, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &PreviousItem, _, cx| {
                this.move_by(Timeline::previous, cx);
            }))
            .on_action(cx.listener(|this, _: &NextItem, _, cx| {
                this.move_by(Timeline::next, cx);
            }))
            .on_action(cx.listener(|this, _: &SecondBack, _, cx| {
                this.move_by(
                    |recorded, from| recorded.at(from.ms.saturating_sub(1000)),
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SecondForward, _, cx| {
                this.move_by(|recorded, from| recorded.at(from.ms + 1000), cx);
            }))
            .on_action(cx.listener(|this, _: &ToStart, _, cx| {
                this.move_by(|_, _| Position::default(), cx);
            }))
            .on_action(cx.listener(|this, _: &ToEnd, _, cx| {
                this.move_by(|recorded, _| recorded.end(), cx);
            }))
            .on_action(cx.listener(|this, _: &TogglePlayback, window, cx| {
                this.toggle_playback(window, cx);
            }))
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(tracker)
                    .child(picture.absolute().size_full())
                    .children(labels),
            )
    }

    /// The times below the track, and how the recording ended.
    fn axis(&self, width: Pixels, cx: &Context<Self>) -> Div {
        let timeline = &self.timeline;
        let end_ms = timeline.recorded.end_ms();
        let step = axis_step(end_ms, width) * 1000;
        let end = ui::format_moment(end_ms);
        let end = if timeline.was_interrupted {
            format!("! Interrupted {end}")
        } else {
            format!("End {end}")
        };
        // What the end needs.
        let room = px(if timeline.was_interrupted { 170. } else { 110. });
        let times = (0..)
            .map(|index| index * step)
            .take_while(|at| *at < end_ms || *at == 0)
            .filter(|at| width * (1. - timeline.fraction(*at)) > room)
            .map(|at| {
                mono(cx)
                    .absolute()
                    .left(relative(timeline.fraction(at)))
                    .child(ui::format_duration(at))
            });
        div()
            .h(AXIS)
            .mx(MARGIN)
            .relative()
            .text_color(theme::colors(cx).muted)
            .children(times)
            .child(mono(cx).absolute().right(px(0.)).child(end))
    }

    /// Explains the marks that there are.
    fn legend(&self, there: &[Shape], cx: &Context<Self>) -> Div {
        let colors = theme::colors(cx);
        let used = Colors {
            mark: colors.foreground,
            selected: colors.link,
            muted: colors.muted,
            warning: warning(cx),
        };
        let shapes = Shape::ALL.into_iter().filter(|shape| there.contains(shape));
        div()
            .mx(MARGIN)
            .flex()
            .flex_wrap()
            .gap_x(px(16.))
            .text_size(px(TOKENS.type_size.caption))
            .line_height(LEGEND_LINE)
            .text_color(colors.muted)
            .children(shapes.map(|shape| {
                let sample = canvas(
                    |_, _, _| (),
                    move |area, (), window, _| {
                        let area = match shape {
                            Shape::Step | Shape::Interrupted => {
                                Bounds::centered_at(area.center(), size(px(4.), px(12.)))
                            }
                            Shape::Incomplete => {
                                Bounds::centered_at(area.center(), size(px(8.), px(6.)))
                            }
                            _ => area,
                        };
                        paint(shape, area, false, used, window);
                    },
                );
                div()
                    .debug_selector(move || shape.selector().into())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(sample.w(px(16.)).h(px(12.)))
                    .child(text!(id = shape.selector(), shape.label()))
            }))
    }

    /// The timeline as one of the parts of a column.
    pub(super) fn timeline_part(&self, width: Pixels, cx: &Context<Self>) -> super::Part {
        let timeline: AnyElement = self.timeline(width, cx).into_any_element();
        (Some(self.timeline.focus.clone()), timeline)
    }
}

/// The brand's warning colour is a fill for light text, and too dark on a dark surface.
fn warning(cx: &App) -> Rgba {
    if theme::is_dark(cx.global::<theme::CurrentAppearance>().0) {
        theme::colors(cx).primary
    } else {
        theme::status_colors().warning
    }
}

#[cfg(test)]
impl Review {
    pub fn recorded_time(&self) -> &Timeline {
        &self.timeline.recorded
    }

    pub fn is_playing(&self) -> bool {
        self.timeline.is_playing()
    }

    pub fn position_ms(&self) -> u64 {
        self.timeline.position.ms
    }

    pub fn track_focus(&self) -> &FocusHandle {
        &self.timeline.track_focus
    }

    /// Where the track is on screen, without the room at its ends.
    pub fn track_on_screen(&self) -> Bounds<Pixels> {
        self.timeline.track.get()
    }

    pub fn moment_shown(&self) -> String {
        self.moment()
    }

    pub fn selected_step(&self) -> Option<StepId> {
        self.selected().map(|(_, step)| step.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_below_the_track_have_room_however_long_the_recording_is() {
        for end_ms in [0, 9, 3000, 60_000, 7_200_000, 200_000_000] {
            for width in [px(300.), px(1200.)] {
                let step = axis_step(end_ms, width);
                let apart = width * (step as f32 * 1000. / end_ms.max(1) as f32);
                assert!(
                    end_ms / 1000 < step || apart >= px(40.),
                    "{end_ms} {width:?}"
                );
            }
        }
        assert_eq!(axis_step(60_000, px(1200.)), 5);
    }
}
