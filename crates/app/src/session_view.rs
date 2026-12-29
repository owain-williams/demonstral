//! One opened demonstration: its setup until it is recorded, and its review afterwards.

use std::sync::Arc;

use demonstral_engine::{Incomplete, Interruption, SessionState};
use demonstral_platform::AppWindow;
use demonstral_storage::{Error, LiveRecording, MissingAsset, Session, SessionId};
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight,
    PromptButton, PromptLevel, Role, ScrollHandle, Stateful, Task, Window, div, prelude::*, px,
    text,
};

use crate::{
    review::{Review, Saving},
    scrolling::{self, follow, region},
    setup::{Setup, Started},
    system::Services,
    theme::{self, TOKENS},
    ui,
};

pub enum SessionViewEvent {
    /// The user leaves, and every edit is saved or given up.
    Closed(Next),
    /// The user started recording this session.
    Started {
        name: String,
        windows: Vec<AppWindow>,
        live: Arc<LiveRecording>,
    },
}

/// Where the user goes from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Library,
    New,
}

enum Content {
    Loading,
    Unreadable(Error),
    /// Not recorded yet.
    Setup(Box<Session>, Entity<Setup>),
    Review(Entity<Review>),
}

pub struct SessionView {
    content: Content,
    /// Whether what is incomplete about the recording is explained, or only named.
    explains_problems: bool,
    details_focus: FocusHandle,
    details_scroll: ScrollHandle,
    export_focus: FocusHandle,
    back_focus: FocusHandle,
    /// What the screen around this scrolls with, unless this fills it.
    scroll: ScrollHandle,
    /// Present while leaving waits for edits to be saved.
    leaving: Option<Task<()>>,
    _load: Task<()>,
}

impl EventEmitter<SessionViewEvent> for SessionView {}

impl SessionView {
    pub fn new(
        services: Services,
        id: SessionId,
        scroll: ScrollHandle,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = services.store.clone();
        let load = cx.background_spawn(async move { store.open(id) });
        Self {
            content: Content::Loading,
            explains_problems: false,
            details_focus: cx.focus_handle().tab_stop(true),
            details_scroll: ScrollHandle::new(),
            export_focus: cx.focus_handle().tab_stop(true),
            back_focus: cx.focus_handle().tab_stop(true),
            scroll,
            leaving: None,
            _load: cx.spawn_in(window, async move |this, cx| {
                let session = load.await;
                this.update_in(cx, |this, window, cx| {
                    this.content = match session {
                        Ok(session) => this.opened_session(services, session, cx),
                        Err(error) => Content::Unreadable(error),
                    };
                    // The steps are what a review starts with, unless the user has gone on already.
                    if let Content::Review(review) = &this.content
                        && !review.read(cx).session().workflow.steps().is_empty()
                        && this.back_focus.is_focused(window)
                    {
                        let steps = review.read(cx).list_focus().clone();
                        window.focus(&steps, cx);
                    }
                    cx.notify();
                })
                .ok();
            }),
        }
    }

    /// Where the focus is until the session is there.
    pub fn back_focus(&self) -> &FocusHandle {
        &self.back_focus
    }

    fn opened_session(
        &self,
        services: Services,
        session: Session,
        cx: &mut Context<Self>,
    ) -> Content {
        let state = session.summary.state;
        if !matches!(state, SessionState::Draft | SessionState::Ready) {
            let review = cx.new(|cx| Review::new(services, session, cx));
            // The header shows whether edits are saved.
            cx.observe(&review, |_, _, cx| cx.notify()).detach();
            return Content::Review(review);
        }
        let is_ready = state == SessionState::Ready;
        let setup =
            cx.new(|cx| Setup::new(services, session.id, is_ready, self.scroll.clone(), cx));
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
        Content::Setup(Box::new(session), setup)
    }

    /// Whether this fills the window and scrolls by itself.
    pub fn is_review(&self) -> bool {
        matches!(self.content, Content::Review(_))
    }

    /// The review part of the screen, if there is a recording.
    pub fn review(&self) -> Option<&Entity<Review>> {
        match &self.content {
            Content::Review(review) => Some(review),
            _ => None,
        }
    }

    /// Leaves once every edit is saved. If that fails, the user decides.
    pub fn close(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        const LEAVE: usize = 1;
        let Content::Review(review) = &self.content else {
            cx.emit(SessionViewEvent::Closed(next));
            return;
        };
        if self.leaving.is_some() {
            return;
        }
        let review = review.clone();
        if review.read(cx).has_marked_areas() {
            // macOS presses the first button for Return, so that is the harmless one.
            let answer = window.prompt(
                PromptLevel::Warning,
                "Leave without applying the redaction?",
                Some(
                    "The areas you marked are not saved, and the stored image still shows what \
                     is in them.",
                ),
                &[
                    PromptButton::cancel("Stay"),
                    PromptButton::new("Leave without applying"),
                ],
                cx,
            );
            self.leaving = Some(cx.spawn_in(window, async move |this, cx| {
                let can_leave = answer.await == Ok(LEAVE);
                this.update_in(cx, |this, window, cx| {
                    this.leaving = None;
                    if can_leave {
                        review.update(cx, |review, cx| review.cancel_redaction(cx));
                        this.close(next, window, cx);
                    }
                })
                .ok();
            }));
            return;
        }
        if *review.read(cx).saving() == Saving::Saved {
            cx.emit(SessionViewEvent::Closed(next));
            return;
        }
        self.leaving = Some(cx.spawn_in(window, async move |this, cx| {
            let mut can_leave = false;
            // Edits made while saving are saved too.
            while !can_leave {
                let save = review.update(cx, |review, cx| review.save(cx));
                can_leave = save.await;
                let has_failed =
                    review.read_with(cx, |review, _| matches!(review.saving(), Saving::Failed(_)));
                if has_failed {
                    let is_removing = review.read_with(cx, |review, _| review.is_removal_waiting());
                    let consequence = if is_removing {
                        "Your latest changes could not be saved, and would be lost. What you \
                         deleted or redacted may still be in Demonstral's storage."
                    } else {
                        "Your latest changes could not be saved, and would be lost."
                    };
                    let answer = cx.update(|window, cx| {
                        // macOS presses the first button for Return, so that is the harmless one.
                        window.prompt(
                            PromptLevel::Warning,
                            "Leave without saving?",
                            Some(consequence),
                            &[
                                PromptButton::cancel("Stay"),
                                PromptButton::new("Leave without saving"),
                            ],
                            cx,
                        )
                    });
                    can_leave = match answer {
                        Ok(answer) => answer.await == Ok(LEAVE),
                        Err(_) => false,
                    };
                    break;
                }
            }
            this.update(cx, |this, cx| {
                this.leaving = None;
                if can_leave {
                    cx.emit(SessionViewEvent::Closed(next));
                }
            })
            .ok();
        }));
    }

    fn back(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let button = ui::secondary_button(
            "back",
            "Back to library",
            cx,
            cx.listener(|this, _, window, cx| this.close(Next::Library, window, cx)),
        )
        .aria_keyshortcuts("Escape")
        // VoiceOver does not say the shortcut itself.
        .aria_description("Escape")
        .track_focus(&self.back_focus)
        .debug_selector(|| "back".into());
        let scroll = (!self.is_review()).then_some(&self.scroll);
        follow("back-part", scroll, button)
    }

    /// The state, and when and how large the session was last saved.
    fn details(&self, session: &Session, state: SessionState, cx: &Context<Self>) -> Div {
        let details = format!(
            "{} · {}",
            ui::format_time(session.modified),
            ui::format_size(session.size)
        );
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(12.))
            .child(text!(ui::state_label(state)))
            .child(
                div()
                    .font_family(TOKENS.font.mono.family.clone())
                    .text_color(theme::colors(cx).muted)
                    .child(text!(details)),
            )
    }

    fn setup_screen(
        &self,
        session: &Session,
        setup: &Entity<Setup>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let state = if setup.read(cx).is_ready() {
            SessionState::Ready
        } else {
            SessionState::Draft
        };
        let goal = match session.workflow.goal.clone() {
            Some(goal) => div().child(text!(goal)),
            None => div()
                .text_color(theme::colors(cx).muted)
                .child(text!("Not specified yet.")),
        };
        self.page(cx)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(ui::heading("title", 1, session.summary.name.clone()))
                    .child(self.details(session, state, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(ui::heading("goal", 2, "Goal"))
                    .child(goal),
            )
            .child(div().w_full().child(setup.clone()))
            .into_any_element()
    }

    fn page(&self, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(24.))
            .child(self.back(cx))
    }

    fn review_screen(&self, review: &Entity<Review>, cx: &Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let session = review.read(cx).session();
        let saving = review.read(cx).saving().clone();
        let status = match &saving {
            Saving::Saved => "All changes saved",
            Saving::Waiting => "Saving…",
            Saving::Failed(_) => "Not saved",
        };
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(self.back(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        ui::heading("title", 1, session.summary.name.clone())
                            .text_size(px(TOKENS.type_size.subhead))
                            .truncate(),
                    )
                    .child(
                        self.details(session, session.summary.state, cx).child(
                            div()
                                .text_color(colors.muted)
                                .child(text!(id = "saving", status)),
                        ),
                    ),
            )
            .children(self.export_button(review, cx));
        let not_saved = match saving {
            Saving::Failed(error) => Some(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        ui::notice("not-saved", "Your latest changes are not saved", error, cx)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(
                        ui::secondary_button("save-again", "Try again", cx, {
                            let review = review.clone();
                            move |_, _, cx| {
                                review.update(cx, |review, cx| review.save(cx)).detach();
                            }
                        })
                        .debug_selector(|| "save-again".into()),
                    ),
            ),
            _ => None,
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(header)
            .children(not_saved.map(|notice| region("not-saved-region", notice)))
            .children(self.problems(session, cx))
            .child(div().flex_1().min_h_0().child(review.clone()))
            .into_any_element()
    }

    /// Opens the export screen, which says what remains to be done. There is none for a recording
    /// without steps.
    fn export_button(&self, review: &Entity<Review>, cx: &Context<Self>) -> Option<Stateful<Div>> {
        const LABEL: &str = "Export…";
        let state = review.read(cx);
        if state.is_export_open() || state.session().workflow.steps().is_empty() {
            return None;
        }
        if !state.can_open_export() {
            // The screen below says what to do about the marked areas first.
            let button = ui::unavailable_button("export", LABEL, cx);
            return Some(button.track_focus(&ui::passed_by(&self.export_focus)));
        }
        let review = review.clone();
        let open = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            review.update(cx, |review, cx| review.open_export(window, cx));
        };
        Some(
            ui::secondary_button("export", LABEL, cx, open)
                .track_focus(&ui::reached(&self.export_focus))
                .debug_selector(|| "open-export".into()),
        )
    }

    /// Names what is incomplete about the recording, and explains it on request, so that it
    /// does not take the space of the evidence.
    fn problems(&self, session: &Session, cx: &Context<Self>) -> Option<Div> {
        let problems = problems(session);
        if problems.is_empty() {
            return None;
        }
        let leads: Vec<_> = problems.iter().map(|(lead, _)| *lead).collect();
        let is_open = self.explains_problems;
        let bar = div()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::BOLD)
                    .child(text!(id = "problems", format!("! {}", leads.join(" · ")))),
            )
            .child(
                ui::secondary_button(
                    "explain",
                    if is_open {
                        "Hide details"
                    } else {
                        "Show details"
                    },
                    cx,
                    cx.listener(|this, _, _, cx| {
                        this.explains_problems = !this.explains_problems;
                        cx.notify();
                    }),
                )
                .aria_expanded(is_open)
                .debug_selector(|| "explain".into()),
            );
        let details =
            is_open.then(|| {
                let ring = ui::inner_focus_ring(cx);
                let details =
                    div()
                        .id("problem-details")
                        .role(Role::Group)
                        .aria_label("What is incomplete")
                        .debug_selector(|| "problem-details".into())
                        .track_focus(&self.details_focus)
                        .focus_visible(move |style| style.shadow(ring))
                        .max_h(px(240.))
                        .p(px(8.))
                        .overflow_y_scroll()
                        .track_scroll(&self.details_scroll)
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .children(problems.into_iter().enumerate().map(
                            |(index, (lead, message))| {
                                ui::notice(("problem", index), lead, message, cx).flex_none()
                            },
                        ));
                // It can be longer than there is room for.
                scrolling::with_keys(details, &self.details_scroll)
            });
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(bar)
                .children(details),
        )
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
    let cause = ui::incomplete_cause(part.cause);
    format!("{when}, because {cause}")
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
    if let Some(error) = &session.unfinished_removal {
        problems.push((
            "Private content not removed yet",
            format!(
                "Something you deleted or redacted is no longer shown, but the original may \
                 still be in Demonstral's storage. {error} Demonstral tries again whenever the \
                 library or this demonstration is opened."
            ),
        ));
    }
    if !session.journal.incomplete.is_empty() {
        let parts = session.journal.incomplete.iter();
        let list: Vec<_> = parts.map(describe_incomplete).collect();
        problems.push((
            "Recording incomplete",
            format!("Interactions may be missing {}.", list.join("; ")),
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
        match &self.content {
            Content::Loading => self.page(cx).into_any_element(),
            Content::Setup(session, setup) => self.setup_screen(session, setup, cx),
            Content::Review(review) => self.review_screen(review, cx),
            Content::Unreadable(error) => self
                .page(cx)
                .child(ui::heading("title", 1, "Can't open this demonstration"))
                .child(
                    ui::notice("problem", "Nothing has been changed", error.to_string(), cx)
                        .w_full(),
                )
                .into_any_element(),
        }
    }
}

#[cfg(test)]
impl SessionView {
    /// Whether the session could be opened, once loading has finished.
    pub fn opened(&self) -> Option<bool> {
        match self.content {
            Content::Loading => None,
            Content::Unreadable(_) => Some(false),
            Content::Setup(..) | Content::Review(_) => Some(true),
        }
    }

    /// The setup part of the screen, if recording has not started.
    pub fn setup(&self) -> Option<&Entity<Setup>> {
        match &self.content {
            Content::Setup(_, setup) => Some(setup),
            _ => None,
        }
    }
}
