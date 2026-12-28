//! The last step of a review: what remains to be done, what will be exported, the final privacy
//! confirmation, and where to put the bundle.

use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use demonstral_engine::{CapturedText, SessionState};
use demonstral_model::{Decision, Requirement};
use gpui::{
    AnyElement, Context, Div, FocusHandle, FontWeight, Role, ScrollHandle, SharedString, Task,
    Window, div, prelude::*, px, text,
};

use super::{Part, Review, checkbox, scroller, tag};
use crate::{theme, ui, workspace};

/// Longest name that is suggested for the folder, in letters.
const LONGEST_NAME: usize = 60;

pub struct Export {
    is_open: bool,
    status: Status,
    focus: FocusHandle,
    confirmation_focus: FocusHandle,
    button_focus: FocusHandle,
    scroll: ScrollHandle,
}

enum Status {
    Idle,
    /// From choosing the folder until the bundle is there.
    Working(#[expect(dead_code, reason = "dropping it cancels the export")] Task<()>),
    /// Where it is, and why the session is not marked as completed, if it is not.
    Done(PathBuf, Option<SharedString>),
    Failed(SharedString),
}

impl Export {
    pub fn new(cx: &Context<Review>) -> Self {
        Self {
            is_open: false,
            status: Status::Idle,
            focus: cx.focus_handle(),
            confirmation_focus: cx.focus_handle().tab_stop(true),
            button_focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    fn is_working(&self) -> bool {
        matches!(self.status, Status::Working(_))
    }

    /// What was said about the last export is not about this version any more.
    pub fn workflow_changed(&mut self) {
        if !self.is_working() {
            self.status = Status::Idle;
        }
    }
}

impl Review {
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
        window.focus(&self.export.focus, cx);
        cx.notify();
    }

    fn close_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.export.is_open = false;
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

    /// Asks for a folder, saves the last edits, and exports what is then saved.
    fn choose_destination(&mut self, cx: &mut Context<Self>) {
        if self.export.is_working() || !self.session.workflow.remaining().is_empty() {
            return;
        }
        let documents = std::env::home_dir().unwrap_or_default().join("Documents");
        let name = folder_name(&self.session.summary.name);
        let choice = cx.prompt_for_new_path(&documents, Some(&name));
        self.export.status = Status::Working(cx.spawn(async move |this, cx| {
            let status = match choice.await {
                Ok(Ok(Some(destination))) => Self::export_to(&this, destination, cx).await,
                Ok(Err(_)) => Status::Failed("The dialog to choose a folder did not open.".into()),
                // Cancelled.
                Ok(Ok(None)) | Err(_) => Status::Idle,
            };
            this.update(cx, |this, cx| {
                this.export.status = status;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    async fn export_to(
        this: &gpui::WeakEntity<Self>,
        destination: PathBuf,
        cx: &mut gpui::AsyncApp,
    ) -> Status {
        let Ok(save) = this.update(cx, |this, cx| this.save(cx)) else {
            return Status::Idle;
        };
        if !save.await {
            return Status::Failed("Your latest changes are not saved. Try again.".into());
        }
        let Ok(saver) = this.read_with(cx, |this, _| this.saver.clone()) else {
            return Status::Idle;
        };
        let path = destination.clone();
        let export = cx.background_spawn(async move {
            saver.while_not_writing(|store, id| {
                demonstral_exporter::export(store, id, &path, SystemTime::now())
            })
        });
        let marked = match export.await {
            Ok(marked) => marked,
            Err(error) => return Status::Failed(error.to_string().into()),
        };
        if marked.is_ok() {
            this.update(cx, |this, _| {
                this.session.summary.state = SessionState::Completed;
                this.session.modified = SystemTime::now();
            })
            .ok();
        }
        let problem = marked.err().map(|error| error.to_string().into());
        Status::Done(destination, problem)
    }

    /// The apps that the exported events name, in the order they were used.
    fn exported_apps(&self) -> Vec<&str> {
        let mut apps = Vec::new();
        for step in self.session.workflow.included() {
            for event in self.events(step) {
                if let Some(app) = event.text(CapturedText::App)
                    && !apps.contains(&app)
                {
                    apps.push(app);
                }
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
            (None, self.export_contents(cx).into_any_element()),
            self.confirmation(cx),
            self.export_button(cx),
        ];
        parts.extend(self.export_result(cx).map(|result| (None, result)));
        let scroll = self.export.scroll.clone();
        self.follow_focus(&parts, &scroll, window);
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
                "This writes a new folder with a guide in Markdown, structured data in JSON and \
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
        let steps = workflow.included().count();
        let gates = workflow
            .included()
            .filter(|step| step.authored().approval_gate.is_some());
        let gates = gates.count();
        let excluded = workflow.steps().iter();
        let excluded = excluded.filter(|step| step.decision() == Decision::Excluded);
        let excluded = excluded.count();
        let apps = match self.exported_apps() {
            apps if apps.is_empty() => "none".into(),
            apps => apps.join(", "),
        };
        let lines = [
            ("steps", format!("Included steps: {steps}")),
            ("gates", format!("Approval gates: {gates}")),
            ("apps", format!("App names: {apps}")),
            (
                "excluded",
                format!("Excluded steps: {excluded}. Only this number is exported."),
            ),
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
        let colors = theme::colors(cx);
        div()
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
        const LABEL: &str = "I checked the goal, the app names, and the text and images of every \
                             included step. They may be shared.";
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
        const LABEL: &str = "Export to a new folder…";
        let is_working = self.export.is_working();
        let is_ready = self.session.workflow.remaining().is_empty();
        let button = if is_ready && !is_working {
            let choose = cx.listener(|this, _, _, cx| this.choose_destination(cx));
            ui::primary_button("export-to", LABEL, cx, choose)
                .track_focus(&self.export.button_focus)
                .debug_selector(|| "export-to".into())
        } else {
            ui::unavailable_button("export-to", LABEL, cx)
                .debug_selector(|| "export-unavailable".into())
        };
        let why = if is_working {
            Some("Exporting…")
        } else if !is_ready {
            Some("Everything marked “To do” above comes first.")
        } else {
            None
        };
        let element = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(button)
            .children(why.map(|why| div().child(text!(id = "why", why))));
        (
            Some(self.export.button_focus.clone()),
            element.into_any_element(),
        )
    }

    fn export_result(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (lead, message, selector) = match &self.export.status {
            Status::Idle | Status::Working(_) => return None,
            Status::Done(path, problem) => {
                let mut message = format!("The folder is at {}.", shown(path));
                if let Some(problem) = problem {
                    message.push_str(&format!(
                        " This demonstration could not be marked as completed. {problem}"
                    ));
                }
                ("✓ Exported", message.into(), "exported")
            }
            Status::Failed(error) => ("! Not exported", error.clone(), "not-exported"),
        };
        let notice = ui::notice("export-result", lead, message, cx)
            .font_weight(FontWeight::NORMAL)
            .debug_selector(move || selector.into());
        Some(notice.into_any_element())
    }
}

fn shown(path: &Path) -> SharedString {
    path.display().to_string().into()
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
