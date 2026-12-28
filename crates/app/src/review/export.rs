//! The last step of a review: what remains to be done, what will be exported, the final privacy
//! confirmation, and where to put the bundle.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use demonstral_engine::{CapturedText, SessionState};
use demonstral_exporter::{Destination, Error, Existing, Exported, Preview};
use demonstral_model::Requirement;
use gpui::{
    AnyElement, AsyncWindowContext, Context, Div, FocusHandle, FontWeight, PromptButton,
    PromptLevel, Role, ScrollHandle, SharedString, Task, WeakEntity, Window, div, prelude::*, px,
    text,
};

use super::{
    Part, Review, checkbox,
    preview::{Cancel, Previewing},
    scroller, tag,
};
use crate::{theme, ui, workspace};

/// Longest name that is suggested for the folder, in letters.
const LONGEST_NAME: usize = 60;

pub struct Export {
    is_open: bool,
    status: Status,
    pub(super) preview: Previewing,
    focus: FocusHandle,
    pub(super) previous_focus: FocusHandle,
    pub(super) next_focus: FocusHandle,
    confirmation_focus: FocusHandle,
    button_focus: FocusHandle,
    reveal_focus: FocusHandle,
    pub(super) toggle_focus: FocusHandle,
    pub(super) guide_focus: FocusHandle,
    pub(super) scroll: ScrollHandle,
}

enum Status {
    Idle,
    /// From choosing the folder until the bundle is there.
    Working {
        stage: Stage,
        cancel: Cancel,
        _task: Task<()>,
    },
    /// Where it is, and what else the user should know.
    Done(PathBuf, String),
    Cancelled,
    Failed(SharedString),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// The user is asked something.
    Choosing,
    Writing,
    /// It is too late to stop if the bundle is being moved into place.
    Cancelling,
}

impl Export {
    pub fn new(cx: &Context<Review>) -> Self {
        Self {
            is_open: false,
            status: Status::Idle,
            preview: Previewing::Later,
            focus: cx.focus_handle(),
            previous_focus: cx.focus_handle().tab_stop(true),
            next_focus: cx.focus_handle().tab_stop(true),
            confirmation_focus: cx.focus_handle().tab_stop(true),
            button_focus: cx.focus_handle().tab_stop(true),
            reveal_focus: cx.focus_handle().tab_stop(true),
            toggle_focus: cx.focus_handle().tab_stop(true),
            guide_focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    fn is_working(&self) -> bool {
        matches!(self.status, Status::Working { .. })
    }
}

impl Review {
    /// What was said about the last export and the next one is not about this version any more.
    pub(super) fn workflow_changed(&mut self, cx: &mut Context<Self>) {
        if !self.export.is_working() {
            self.export.status = Status::Idle;
        }
        self.update_preview(cx);
    }

    /// Whether there is anything to export, and nothing on screen would be lost by looking.
    pub fn can_open_export(&self) -> bool {
        self.selected().is_some() && !self.has_marked_areas()
    }

    pub fn is_export_open(&self) -> bool {
        self.export.is_open
    }

    pub fn open_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open_export() {
            return;
        }
        self.draft = None;
        self.text_edit = None;
        self.export.is_open = true;
        self.open_written_details();
        window.focus(&self.export.focus, cx);
        // A draft that is open is still up to date.
        if self.can_preview() {
            self.prepare_preview(Duration::ZERO, cx);
        }
        cx.notify();
    }

    fn close_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.export.is_open = false;
        if self.can_preview() {
            self.clear_preview(cx);
        }
        window.focus(&self.list_focus, cx);
        cx.notify();
    }

    fn toggle_confirmation(&mut self, cx: &mut Context<Self>) {
        if self.export.is_working() {
            return;
        }
        let workflow = &mut self.session.workflow;
        let is_confirmed = !workflow.remaining().contains(&Requirement::Confirmation);
        if workflow.confirm(!is_confirmed) {
            self.changed(cx);
        }
    }

    /// Asks for a folder, and whether to replace an earlier export there. Then saves the last
    /// edits, and exports what is then saved if it is what the preview shows.
    fn choose_destination(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export.is_working() || !self.session.workflow.remaining().is_empty() {
            return;
        }
        let Some(preview) = self.export.preview.ready().cloned() else {
            return;
        };
        let documents = std::env::home_dir().unwrap_or_default().join("Documents");
        let name = folder_name(&self.session.summary.name);
        let choice = cx.prompt_for_new_path(&documents, Some(&name));
        let task = cx.spawn_in(window, async move |this, cx| {
            let status = match choice.await {
                Ok(Ok(Some(destination))) => Self::export_to(&this, preview, destination, cx).await,
                Ok(Err(_)) => Status::Failed("The dialog to choose a folder did not open.".into()),
                // Cancelled.
                Ok(Ok(None)) | Err(_) => Status::Idle,
            };
            this.update_in(cx, |this, window, cx| {
                this.export.status = status;
                if this.export.is_open && matches!(this.export.status, Status::Done(..)) {
                    // This also scrolls the result into view.
                    window.focus(&this.export.reveal_focus, cx);
                }
                cx.notify();
            })
            .ok();
        });
        self.export.status = Status::Working {
            stage: Stage::Choosing,
            cancel: Cancel::default(),
            _task: task,
        };
        cx.notify();
    }

    async fn export_to(
        this: &WeakEntity<Self>,
        preview: Arc<Preview>,
        destination: PathBuf,
        cx: &mut AsyncWindowContext,
    ) -> Status {
        let failed = |error: Error| Status::Failed(error.to_string().into());
        let Ok(id) = this.read_with(cx, |this, _| this.session.id) else {
            return Status::Idle;
        };
        let path = destination.clone();
        let inspect = cx.background_spawn(async move { demonstral_exporter::inspect(&path, id) });
        let existing = match inspect.await {
            Ok(Destination::Free) => Existing::Keep,
            Ok(Destination::SameWorkflow) => {
                if !Self::may_replace(this, &destination, cx).await {
                    return Status::Idle;
                }
                Existing::Replace
            }
            Err(error) => return failed(error),
        };

        let started = this.update(cx, |this, cx| {
            let Status::Working { stage, cancel, .. } = &mut this.export.status else {
                return None;
            };
            *stage = Stage::Writing;
            let is_cancelled = cancel.check();
            cx.notify();
            Some((this.save(cx), this.saver.clone(), is_cancelled))
        });
        let Ok(Some((save, saver, is_cancelled))) = started else {
            return Status::Idle;
        };
        if !save.await {
            return Status::Failed("Your latest changes are not saved. Try again.".into());
        }
        let path = destination.clone();
        let export = cx.background_spawn(async move {
            saver.while_not_writing(|store, _| {
                preview.export(store, &path, existing, SystemTime::now(), &is_cancelled)
            })
        });
        let Exported { marked, leftover } = match export.await {
            Ok(exported) => exported,
            Err(Error::Cancelled) => return Status::Cancelled,
            Err(error) => {
                // Something may have changed on disk, and the preview has to say so too.
                this.update(cx, |this, cx| {
                    if this.export.is_open && this.can_preview() {
                        this.prepare_preview(Duration::ZERO, cx);
                    }
                })
                .ok();
                return failed(error);
            }
        };
        let mut notes = String::new();
        if let Some(leftover) = leftover {
            notes = format!(
                " The export it replaced could not be removed completely, and is now at {}. \
                 Delete it yourself.",
                shown(&leftover)
            );
        }
        match marked {
            Ok(()) => {
                this.update(cx, |this, _| {
                    this.session.summary.state = SessionState::Completed;
                    this.session.modified = SystemTime::now();
                })
                .ok();
            }
            Err(error) => notes.push_str(&format!(
                " This demonstration could not be marked as completed. {error}"
            )),
        }
        Status::Done(destination, notes)
    }

    async fn may_replace(
        this: &WeakEntity<Self>,
        destination: &Path,
        cx: &mut AsyncWindowContext,
    ) -> bool {
        const REPLACE: usize = 1;
        let name = destination.file_name().unwrap_or_default();
        let detail = format!(
            "“{}” is an earlier export of this demonstration. The new one takes the place of the \
             whole folder, including anything that was changed in its files since. This cannot be \
             undone. If the export fails or is cancelled, the earlier one stays as it is.",
            name.display()
        );
        // macOS presses the first button for Return, so that is the harmless one.
        let answer = this.update_in(cx, |_, window, cx| {
            window.prompt(
                PromptLevel::Warning,
                "Replace the earlier export?",
                Some(&detail),
                &[
                    PromptButton::cancel("Cancel"),
                    PromptButton::new("Replace export"),
                ],
                cx,
            )
        });
        match answer {
            Ok(answer) => answer.await == Ok(REPLACE),
            Err(_) => false,
        }
    }

    pub fn cancel_export(&mut self, cx: &mut Context<Self>) {
        if let Status::Working { stage, cancel, .. } = &mut self.export.status {
            cancel.cancel();
            *stage = Stage::Cancelling;
            cx.notify();
        }
    }

    fn reveal_export(&mut self, cx: &mut Context<Self>) {
        let Status::Done(path, _) = &self.export.status else {
            return;
        };
        let path = path.clone();
        cx.spawn(async move |this, cx| {
            let looked_for = path.clone();
            let is_there = cx
                .background_spawn(async move { looked_for.is_dir() })
                .await;
            this.update(cx, |this, cx| {
                if is_there && this.system.reveal_folder(&path) {
                    return;
                }
                if let Status::Done(current, notes) = &mut this.export.status
                    && *current == path
                {
                    *notes =
                        " It cannot be shown in Finder. It may have been moved or deleted since."
                            .into();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The apps that the exported events name, in the order they were used.
    fn exported_apps(&self) -> Vec<&str> {
        let steps = self.session.workflow.included();
        let mut events: Vec<_> = steps.flat_map(|step| self.events(step)).collect();
        events.sort_by_key(|event| event.id);
        let mut apps = Vec::new();
        for event in events {
            if let Some(app) = event.text(CapturedText::App)
                && !apps.contains(&app)
            {
                apps.push(app);
            }
        }
        apps
    }
}

/// A folder name made of the letters and digits of a demonstration's name.
fn folder_name(name: &str) -> String {
    let mut folder = String::new();
    for letter in name.to_lowercase().chars().take(LONGEST_NAME) {
        if letter.is_alphanumeric() {
            folder.push(letter);
        } else if !folder.is_empty() && !folder.ends_with('-') {
            folder.push('-');
        }
    }
    match folder.trim_end_matches('-') {
        "" => "workflow".into(),
        folder => format!("{folder}-workflow"),
    }
}

// What is on screen.
impl Review {
    pub(super) fn export_screen(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut parts = vec![
            (None, self.export_title(cx).into_any_element()),
            (None, self.requirements(cx).into_any_element()),
            self.goal(cx),
        ];
        parts.extend(self.details_parts(cx));
        parts.extend(self.input_parts(cx));
        parts.push((None, self.export_contents(cx).into_any_element()));
        parts.extend(self.preview_parts(window, cx));
        parts.extend([self.confirmation(cx), self.export_button(cx)]);
        parts.extend(self.export_result(cx));
        let scroll = self.export.scroll.clone();
        self.follow_focus(&parts, &scroll, window, cx);
        div()
            .size_full()
            .track_focus(&self.export.focus)
            // Escape goes back to the steps first, and only then leaves the screen.
            .on_action(cx.listener(|this, _: &workspace::Back, window, cx| {
                this.close_export(window, cx);
            }))
            .debug_selector(|| "export".into())
            .child(
                scroller("export-parts", &scroll, parts)
                    .size_full()
                    .max_w(px(760.)),
            )
            .into_any_element()
    }

    fn export_title(&self, cx: &Context<Self>) -> Div {
        let back = cx.listener(|this, _, window, cx| this.close_export(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(ui::heading("export-title", 2, "Export for handoff"))
                    .child(
                        ui::secondary_button("back-to-steps", "Back to steps", cx, back)
                            .aria_keyshortcuts("Escape")
                            .debug_selector(|| "back-to-steps".into()),
                    ),
            )
            .child(text!(
                "This writes a folder with a guide in Markdown, structured data in JSON and \
                 the screenshots of the reviewed steps. It can be read without Demonstral. \
                 Nothing is uploaded or shared."
            ))
    }

    /// Names every text entry that nobody has explained yet.
    pub fn text_entry_summary(&self) -> String {
        let unanswered: Vec<_> = self
            .session
            .workflow
            .needing_input()
            .map(|step| format!("{}: {}", step.id, self.heading(step)))
            .collect();
        if unanswered.is_empty() {
            return "No text entry needs your input.".into();
        }
        format!(
            "Write an instruction for each text entry, or exclude it. {}",
            unanswered.join("; ")
        )
    }

    /// Each thing that has to be done, and whether it is.
    fn requirements(&self, cx: &Context<Self>) -> Div {
        let remaining = self.session.workflow.remaining();
        let rows = Requirement::ALL.map(|requirement| {
            let is_done = !remaining.contains(&requirement);
            let (name, selector, what) = match requirement {
                Requirement::Goal if is_done => ("goal", "todo-goal", "A goal is written.".into()),
                Requirement::Goal => ("goal", "todo-goal", "Write a goal.".into()),
                Requirement::Decisions => ("decisions", "todo-decisions", self.undecided_summary()),
                Requirement::TextEntries => (
                    "text-entries",
                    "todo-text-entries",
                    self.text_entry_summary(),
                ),
                Requirement::Parameters => ("inputs", "todo-inputs", self.input_summary()),
                Requirement::IncludedStep if is_done => (
                    "included",
                    "todo-included",
                    "At least one step is included.".into(),
                ),
                Requirement::IncludedStep => (
                    "included",
                    "todo-included",
                    "Every step is excluded. Include at least one.".into(),
                ),
                Requirement::Confirmation if is_done => (
                    "confirmation",
                    "todo-confirmation",
                    "The final privacy check is confirmed.".into(),
                ),
                Requirement::Confirmation => (
                    "confirmation",
                    "todo-confirmation",
                    "Confirm the final privacy check below. Any later change means confirming \
                     again."
                        .into(),
                ),
            };
            let status = theme::status_colors();
            let mark = if is_done {
                tag("✓", "Done", status.reviewed)
            } else {
                tag("!", "To do", status.warning)
            };
            let row = div()
                .id(name)
                .role(Role::ListItem)
                .flex()
                .items_start()
                .gap(px(12.))
                // As wide as the wider one, so that the texts are aligned.
                .child(div().flex_none().w(px(68.)).flex().child(mark))
                .child(div().flex_1().min_w_0().child(text!(id = "what", what)));
            if is_done {
                row
            } else {
                row.debug_selector(move || selector.into())
            }
        });
        let undecided = self.session.workflow.undecided().next().map(|step| {
            let id = step.id;
            let go = cx.listener(move |this, _, window, cx| {
                this.close_export(window, cx);
                this.select(id, cx);
            });
            ui::secondary_button("go-to-undecided", format!("Go to {id}"), cx, go)
                .self_start()
                .debug_selector(|| "go-to-undecided".into())
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(ui::heading("requirements", 2, "What has to be done"))
            .child(
                div()
                    .id("requirement-list")
                    .role(Role::List)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(rows),
            )
            .children(undecided)
    }

    /// What is in the bundle besides what was reviewed step by step, and what is not.
    fn export_contents(&self, cx: &Context<Self>) -> Div {
        let workflow = &self.session.workflow;
        let (steps, excluded, gates, screenshots) = match self.export.preview.ready() {
            // Counted in the bundle itself.
            Some(preview) => {
                let counts = preview.counts();
                (
                    counts.steps,
                    counts.excluded_steps,
                    counts.approval_gates,
                    Some(counts.screenshots),
                )
            }
            None => {
                let steps = workflow.included().count();
                let gated = workflow
                    .included()
                    .filter(|step| step.authored().approval_gate.is_some());
                (steps, workflow.steps().len() - steps, gated.count(), None)
            }
        };
        let unresolved = workflow.unresolved_items();
        let inputs = workflow.details().parameters.len();
        let apps = match self.exported_apps() {
            apps if apps.is_empty() => "none".into(),
            apps => apps.join(", "),
        };
        let lines = [
            ("steps", format!("Steps: {steps}")),
            (
                "screenshots",
                match screenshots {
                    Some(count) => {
                        format!("Screenshots: {count}. One that several steps share counts once.")
                    }
                    None => "Screenshots: counted once the preview is ready.".into(),
                },
            ),
            (
                "excluded",
                format!("Excluded steps: {excluded}. Only this number is exported."),
            ),
            (
                "unresolved",
                format!("Unresolved items: {unresolved}. These are the unresolved questions."),
            ),
            ("gates", format!("Approval gates: {gates}")),
            ("inputs", format!("Inputs: {inputs}")),
            ("apps", format!("App names: {apps}")),
            (
                "times",
                "When steps were recorded, and when recording was paused, suspended or incomplete, \
                 with a general reason."
                    .into(),
            ),
            (
                "left-out",
                "Left out: window titles, the name of this demonstration, and everything you \
                 deleted or redacted."
                    .into(),
            ),
        ];
        let summary = format!(
            "counts-{steps}-{}-{excluded}-{unresolved}-{gates}",
            screenshots.map_or("unknown".into(), |count| count.to_string())
        );
        let colors = theme::colors(cx);
        div()
            .debug_selector(move || summary)
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(ui::heading("contents", 2, "What will be exported"))
            .child(
                div()
                    .id("contents-list")
                    .role(Role::List)
                    .children(lines.map(|(name, line)| {
                        div()
                            .id(name)
                            .role(Role::ListItem)
                            .py(px(4.))
                            .border_t_1()
                            .border_color(colors.border)
                            .child(text!(id = "line", line))
                    })),
            )
    }

    fn confirmation(&self, cx: &Context<Self>) -> Part {
        const LABEL: &str = "I checked the goal, the workflow details, the inputs, the app names, \
                             and the text and images of every included step. They may be shared.";
        let remaining = self.session.workflow.remaining();
        let is_confirmed = !remaining.contains(&Requirement::Confirmation);
        let can_change = remaining.iter().all(|r| *r == Requirement::Confirmation);
        let colors = theme::colors(cx);
        let element = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(ui::heading("privacy", 2, "Final privacy check"))
            .child(div().text_color(colors.muted).child(text!(
                "Demonstral cannot find all sensitive information automatically. Whoever gets \
                 the folder can read everything in it."
            )))
            .child(if can_change {
                let toggle = cx.listener(|this: &mut Self, _, _, cx| this.toggle_confirmation(cx));
                let focus = &self.export.confirmation_focus;
                checkbox("confirm", LABEL, is_confirmed, focus, cx, toggle).into_any_element()
            } else {
                div()
                    .text_color(colors.muted)
                    .debug_selector(|| "confirm-later".into())
                    .child(text!("You can confirm this once everything else is done."))
                    .into_any_element()
            });
        (
            Some(self.export.confirmation_focus.clone()),
            element.into_any_element(),
        )
    }

    fn export_button(&self, cx: &Context<Self>) -> Part {
        const LABEL: &str = "Export to a folder…";
        let stage = match &self.export.status {
            Status::Working { stage, .. } => Some(*stage),
            _ => None,
        };
        let has_all = self.session.workflow.remaining().is_empty();
        let why = match (stage, &self.export.preview) {
            (Some(Stage::Choosing), _) => Some("Choose where to put it."),
            (Some(Stage::Writing), _) => Some("Exporting…"),
            (Some(Stage::Cancelling), _) => Some("Cancelling…"),
            _ if !has_all => Some("Everything marked “To do” above comes first."),
            (None, Previewing::Ready(_)) => None,
            (None, Previewing::Failed(..)) => Some("The problem under Preview comes first."),
            (None, _) => Some("The preview comes first."),
        };
        let export = match why {
            None => {
                let choose = cx.listener(|this, _, window, cx| this.choose_destination(window, cx));
                ui::primary_button("export-to", LABEL, cx, choose)
                    .track_focus(&self.export.button_focus)
                    .debug_selector(|| "export-to".into())
            }
            Some(_) => ui::unavailable_button("export-to", LABEL, cx)
                .debug_selector(|| "export-unavailable".into()),
        };
        // Takes over the focus from the other, which is not available meanwhile.
        let cancel = (stage == Some(Stage::Writing)).then(|| {
            let cancel = cx.listener(|this, _, _, cx| this.cancel_export(cx));
            ui::secondary_button("cancel-export", "Cancel export", cx, cancel)
                .track_focus(&self.export.button_focus)
                .debug_selector(|| "cancel-export".into())
        });
        let element = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(export)
            .children(cancel)
            .children(why.map(|why| div().child(text!(id = "why", why))));
        (
            Some(self.export.button_focus.clone()),
            element.into_any_element(),
        )
    }

    fn export_result(&self, cx: &Context<Self>) -> Option<Part> {
        let (lead, message, selector) = match &self.export.status {
            Status::Idle | Status::Working { .. } => return None,
            Status::Done(path, notes) => {
                let message = format!("The folder is at {}.{notes}", shown(path));
                ("✓ Exported", message.into(), "exported")
            }
            Status::Cancelled => (
                "– Export cancelled",
                "Nothing was exported. If there was an earlier export, it is unchanged.".into(),
                "export-cancelled",
            ),
            Status::Failed(error) => ("! Not exported", error.clone(), "not-exported"),
        };
        let notice = ui::notice("export-result", lead, message, cx)
            .font_weight(FontWeight::NORMAL)
            .debug_selector(move || selector.into());
        if !matches!(self.export.status, Status::Done(..)) {
            return Some((None, notice.into_any_element()));
        }
        let focus = &self.export.reveal_focus;
        let reveal = cx.listener(|this, _, _, cx| this.reveal_export(cx));
        let reveal = ui::secondary_button("reveal", "Show in Finder", cx, reveal)
            .track_focus(focus)
            .self_start()
            .debug_selector(|| "reveal".into());
        let element = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(notice)
            .child(reveal);
        Some((Some(focus.clone()), element.into_any_element()))
    }
}

fn shown(path: &Path) -> SharedString {
    path.display().to_string().into()
}

#[cfg(test)]
impl Review {
    /// Shows the first step in the preview, and what an export says when it is done.
    pub fn show_exported_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_part(1, window, cx);
        let path = PathBuf::from("/Users/you/Documents/approve-a-refund-workflow");
        self.export.status = Status::Done(path, String::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_plain() {
        assert_eq!(folder_name("Book a slot"), "book-a-slot-workflow");
        assert_eq!(folder_name("../A/b: “Ü” "), "a-b-ü-workflow");
        assert_eq!(folder_name("…"), "workflow");
        assert!(folder_name(&"long ".repeat(50)).chars().count() < 80);
    }
}
