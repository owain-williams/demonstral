//! The library: the first screen, listing saved demonstrations.

use demonstral_engine::{SessionAction, SessionState};
use demonstral_platform::{CaptureSupport, capture_support};
use demonstral_storage::{Result, SessionEntry, SessionId, SessionStore};
use gpui::{
    AnyElement, Context, EventEmitter, FocusHandle, FontWeight, PromptButton, PromptLevel, Role,
    ScrollHandle, SharedString, Task, Window, div, prelude::*, px, text,
};

use crate::{
    scrolling::follow,
    theme::{self, TOKENS},
    ui,
};

const WORKFLOW: [(&str, &str); 3] = [
    (
        "Capture",
        "Choose the windows to show, then start. Nothing is recorded until you do.",
    ),
    (
        "Review",
        "Check the evidence for each step, say what it is for, and remove anything sensitive.",
    ),
    (
        "Hand off",
        "Export the reviewed steps as a workflow bundle an AI agent can read.",
    ),
];

/// Tells the user what this build can record.
pub fn recording_availability() -> &'static str {
    match capture_support() {
        CaptureSupport::PointerAndFocus => {
            "This build records clicks, double-clicks, right-clicks, scrolling and dragging, with \
             screenshots of the chosen windows. It marks where text may have been entered, but never \
             records what is typed."
        }
    }
}

/// Lists the sessions. A session is ready only while its setup screen is open, because the
/// chosen window is not saved, so one that was left ready is a draft again. Deletions and
/// redactions that were cut short are finished.
fn load(store: &SessionStore) -> Result<Vec<SessionEntry>> {
    let sessions = store.list()?;
    let mut changed = false;
    for session in &sessions {
        if session.summary.is_ok() {
            // What the user deleted or redacted must not stay until they happen to open this session. If
            // this fails, it is tried again then.
            changed |= store.finish_removal(session.id).unwrap_or(false);
        }
        if matches!(&session.summary, Ok(summary) if summary.state == SessionState::Ready) {
            // If this fails, setup corrects it when the session is opened.
            changed |= store
                .transition(session.id, SessionAction::BackToDraft)
                .is_ok();
        }
    }
    if changed { store.list() } else { Ok(sessions) }
}

pub enum LibraryEvent {
    New,
    Open(SessionId),
}

pub struct Library {
    store: SessionStore,
    /// `None` until the first load finishes.
    sessions: Option<Result<Vec<SessionEntry>>>,
    delete_problem: Option<SharedString>,
    /// What the screen around this scrolls with.
    scroll: ScrollHandle,
    new_focus: FocusHandle,
    /// The session the user comes back from, and the button that opens it again.
    returning: Option<SessionId>,
    open_focus: FocusHandle,
    /// Replacing this cancels an earlier load.
    _load: Task<()>,
}

impl EventEmitter<LibraryEvent> for Library {}

impl Library {
    pub fn new(
        store: SessionStore,
        returning: Option<SessionId>,
        scroll: ScrollHandle,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut library = Self {
            store,
            sessions: None,
            delete_problem: None,
            scroll,
            new_focus: cx.focus_handle().tab_stop(true),
            returning,
            open_focus: cx.focus_handle().tab_stop(true),
            _load: Task::ready(()),
        };
        library.reload(window, cx);
        library
    }

    /// Where the focus is until the sessions are there.
    pub fn new_focus(&self) -> &FocusHandle {
        &self.new_focus
    }

    fn reload(&mut self, window: &Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let load = cx.background_spawn(async move { load(&store) });
        self._load = cx.spawn_in(window, async move |this, cx| {
            let sessions = load.await;
            this.update_in(cx, |this, window, cx| {
                let is_first = this.sessions.is_none();
                this.sessions = Some(sessions);
                // Unless the user has gone on already.
                if is_first && this.can_return() && this.new_focus.is_focused(window) {
                    window.focus(&this.open_focus, cx);
                }
                cx.notify();
            })
            .ok();
        });
    }

    fn can_return(&self) -> bool {
        let sessions = self.sessions.iter().flatten().flatten();
        let mut found = sessions.filter(|entry| Some(entry.id) == self.returning);
        found.any(|entry| entry.summary.is_ok())
    }

    fn confirm_delete(
        &mut self,
        id: SessionId,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        const DELETE: usize = 1;
        // macOS presses the first button for Return, so that is the harmless one.
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Delete {title}?"),
            Some(
                "This removes its steps, events and screenshots from Demonstral, and cannot be \
                 undone. Copies in backups are not affected.",
            ),
            &[PromptButton::cancel("Cancel"), PromptButton::new("Delete")],
            cx,
        );
        let store = self.store.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(DELETE) {
                return;
            }
            let deleted = cx.background_spawn(async move { store.delete(id) }).await;
            this.update_in(cx, |this, window, cx| {
                this.delete_problem = deleted.err().map(|error| error.to_string().into());
                this.reload(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn row(&self, index: usize, entry: &SessionEntry, cx: &Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let id = entry.id;
        let (name, state, problem): (SharedString, _, _) = match &entry.summary {
            Ok(summary) => (
                summary.name.clone().into(),
                ui::state_label(summary.state),
                None,
            ),
            Err(error) => (
                "Unreadable demonstration".into(),
                "Can't be opened",
                Some(error.to_string()),
            ),
        };
        // What the delete prompt calls it.
        let title = match &entry.summary {
            Ok(_) => format!("“{name}”"),
            Err(_) => "this unreadable demonstration".into(),
        };
        let can_open = problem.is_none();
        let details = format!(
            "{} · {}",
            ui::format_time(entry.modified),
            ui::format_size(entry.size)
        );

        let row = div()
            .id(("session", index))
            .role(Role::ListItem)
            .aria_label(name.clone())
            .flex()
            .items_center()
            .gap(px(16.))
            .py(px(16.))
            .border_t_1()
            .border_color(colors.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(TOKENS.type_size.body_large))
                            .font_weight(FontWeight::BOLD)
                            .child(text!(id = "name", name.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(12.))
                            .child(text!(id = "state", state))
                            .child(
                                div()
                                    .font_family(TOKENS.font.mono.family.clone())
                                    .text_color(colors.muted)
                                    .child(text!(id = "details", details)),
                            ),
                    )
                    .children(problem.map(|problem| {
                        div()
                            .text_color(colors.muted)
                            .child(text!(id = "problem", problem))
                    })),
            )
            .when(can_open, |row| {
                row.child(
                    ui::secondary_button(
                        "open",
                        "Open",
                        cx,
                        cx.listener(move |_, _, _, cx| cx.emit(LibraryEvent::Open(id))),
                    )
                    .aria_label(format!("Open {name}"))
                    .when(self.returning == Some(id), |button| {
                        button.track_focus(&self.open_focus)
                    })
                    .debug_selector(move || format!("open-{index}")),
                )
            })
            .child(
                ui::secondary_button(
                    "delete",
                    "Delete…",
                    cx,
                    cx.listener({
                        let title = title.clone();
                        move |this, _, window, cx| this.confirm_delete(id, &title, window, cx)
                    }),
                )
                .aria_label(format!("Delete {title}"))
                .debug_selector(move || format!("delete-{index}")),
            );
        follow(("session-part", index), Some(&self.scroll), row).into_any_element()
    }

    fn empty_state(&self, cx: &Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let steps = WORKFLOW
            .iter()
            .enumerate()
            .map(|(index, (name, description))| {
                div()
                    .flex()
                    .gap(px(16.))
                    .py(px(16.))
                    .border_t_1()
                    .border_color(colors.border)
                    .child(
                        div()
                            .flex_none()
                            .w(px(24.))
                            .font_family(TOKENS.font.mono.family.clone())
                            .text_color(colors.muted)
                            .child(text!(id = ("number", index), (index + 1).to_string())),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(80.))
                            .font_weight(FontWeight::BOLD)
                            .child(text!(id = ("name", index), *name)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(colors.muted)
                            .child(text!(id = ("description", index), *description)),
                    )
            });
        div()
            .flex()
            .flex_col()
            .max_w(px(640.))
            .child(ui::heading("empty-heading", 2, "No demonstrations yet"))
            .child(
                div()
                    .mt(px(8.))
                    .mb(px(24.))
                    .text_size(px(TOKENS.type_size.body_large))
                    .text_color(colors.muted)
                    .child(text!(
                        "Show a task once and keep it as steps you can review and hand to an \
                         agent. Your demonstrations will be listed here."
                    )),
            )
            .children(steps)
            .child(
                div()
                    .pt(px(16.))
                    .border_t_1()
                    .border_color(colors.border)
                    .child(text!(recording_availability())),
            )
            .into_any_element()
    }
}

impl Render for Library {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.sessions {
            None => div().into_any_element(),
            Some(Err(error)) => {
                ui::notice("problem", "Can't show the library", error.to_string(), cx)
                    .into_any_element()
            }
            Some(Ok(sessions)) if sessions.is_empty() => self.empty_state(cx),
            Some(Ok(sessions)) => div()
                .id("sessions")
                .role(Role::List)
                .aria_label("Demonstrations")
                .children(
                    sessions
                        .iter()
                        .enumerate()
                        .map(|(index, entry)| self.row(index, entry, cx)),
                )
                .into_any_element(),
        };

        div()
            .flex()
            .flex_col()
            .gap(px(32.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .child(ui::heading("title", 1, "Library"))
                    .child(follow(
                        "new-part",
                        Some(&self.scroll),
                        ui::primary_button(
                            "new",
                            "New demonstration",
                            cx,
                            cx.listener(|_, _, _, cx| cx.emit(LibraryEvent::New)),
                        )
                        .aria_keyshortcuts("Command+N")
                        // VoiceOver does not say the shortcut itself.
                        .aria_description("Command-N")
                        .track_focus(&self.new_focus)
                        .debug_selector(|| "new".into()),
                    )),
            )
            .children(
                self.delete_problem
                    .clone()
                    .map(|problem| ui::notice("delete-problem", "Not deleted", problem, cx)),
            )
            .child(content)
    }
}
