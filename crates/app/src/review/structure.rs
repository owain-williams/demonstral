//! Changing which steps there are and their order, and undoing changes. None of it changes the
//! recorded events.

use demonstral_model::{CannotCombine, Decision, EventId, History, Kind, Step, StepId, Workflow};
use demonstral_storage::Session;
use gpui::{AnyElement, Context, Div, Focusable, Stateful, Window, div, prelude::*, px, text};

use super::{Field, Part, Review, redaction};
use crate::{theme, ui};

/// What the buttons to undo and redo it call it.
fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::Typing(_) => "typing",
        Kind::Edit => "edit",
        Kind::Exclusion => "exclusion change",
        Kind::Combine => "combine",
        Kind::Split => "split",
        Kind::Move => "move",
        Kind::Add => "added step",
        Kind::Annotation | Kind::Adjusting(..) => "annotation",
    }
}

/// Where in the recording a step comes from, whatever its place in the guide is now.
pub fn origin(step: &Step) -> String {
    match &step.source_events[..] {
        [] => "Human-authored".into(),
        [event] => format!("Recorded position {}", event.0),
        events => format!("Recorded positions {}", ranges(events)),
    }
}

/// Such as "1, 3–5".
fn ranges(events: &[EventId]) -> String {
    let runs = events.chunk_by(|a, b| a.0 + 1 == b.0);
    let runs = runs.map(|run| match run {
        [first, .., last] => format!("{}–{}", first.0, last.0),
        [one] => one.0.to_string(),
        [] => String::new(),
    });
    runs.collect::<Vec<_>>().join(", ")
}

// What the user does.
impl Review {
    /// Makes a change to the steps that decides which one to show next.
    fn reshape(
        &mut self,
        change: impl FnOnce(&mut Session) -> Option<StepId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // They are on an image that may not be shown afterwards.
        if self.has_marked_areas() {
            return false;
        }
        let Some(show) = change(&mut self.session) else {
            return false;
        };
        self.show_changed(show, cx);
        // The control that was used can be gone.
        window.focus(&self.list_focus, cx);
        self.changed(cx);
        true
    }

    fn combine(
        &mut self,
        first: StepId,
        second: StepId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let combine = |session: &mut Session| {
            let is_done = session
                .history
                .combine(&mut session.workflow, first, second);
            is_done.then_some(first)
        };
        self.reshape(combine, window, cx);
    }

    fn split(&mut self, id: StepId, at: EventId, window: &mut Window, cx: &mut Context<Self>) {
        let split = |session: &mut Session| {
            let step = session.workflow.step(id)?;
            let later = step.source_events.iter().skip_while(|event| **event != at);
            let events = &session.journal.events;
            // The same as each of these events would have had as a step of its own. `None` if text
            // was entered in one, because only the user can say what.
            let instructions: Option<Vec<_>> = later
                .filter_map(|id| events.binary_search_by_key(id, |event| event.id).ok())
                .map(|index| events[index].action.instruction())
                .collect();
            let instruction = instructions.map(|instructions| instructions.join(". "));
            let [first, _] = session
                .history
                .split(&mut session.workflow, id, at, instruction)?;
            Some(first)
        };
        self.reshape(split, window, cx);
    }

    fn add_after(&mut self, id: StepId, window: &mut Window, cx: &mut Context<Self>) {
        let add = |session: &mut Session| {
            let add = |workflow: &mut Workflow| workflow.insert_step_after(id);
            session
                .history
                .change(&mut session.workflow, Kind::Add, Some(id), add)
        };
        if self.reshape(add, window, cx)
            && let Some(editor) = &self.editor
        {
            // There is nothing to it before this is written.
            let instruction = editor.input(Field::Instruction).focus_handle(cx);
            window.focus(&instruction, cx);
        }
    }

    /// Moves the selected step up or down by one.
    pub(super) fn move_selected(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_marked_areas() {
            return;
        }
        let Some((index, step)) = self.selected() else {
            return;
        };
        let id = step.id;
        let Some(to) = index.checked_add_signed(by) else {
            return;
        };
        let Session {
            history, workflow, ..
        } = &mut self.session;
        let is_moved = history.change(workflow, Kind::Move, Some(id), |workflow| {
            workflow.move_step(id, to)
        });
        if !is_moved {
            return;
        }
        self.scroll_list_to(to);
        // At either end, the button that was used is not available any more.
        if to == 0 || to + 1 == self.session.workflow.steps().len() {
            window.focus(&self.list_focus, cx);
        }
        self.changed(cx);
    }

    /// Not during a redaction: what was marked or typed for it would be lost, and an earlier change
    /// reversed instead.
    fn can_undo(&self) -> bool {
        !self.has_marked_areas() && self.text_edit.is_none()
    }

    /// Reverses the last change of this session that was not permanent.
    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go_through_history(History::undo, window, cx);
    }

    /// Makes the change again that was undone last, unless there was another one since.
    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go_through_history(History::redo, window, cx);
    }

    fn go_through_history(
        &mut self,
        go: impl FnOnce(&mut History, &mut Workflow) -> Option<Option<StepId>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_undo() {
            return;
        }
        // The fields are made anew, so the focus has to go from the old one to the new.
        let is_in_goal = self.goal.focus_handle(cx).is_focused(window);
        let field = self.editor.as_ref().and_then(|editor| {
            Field::ALL
                .into_iter()
                .find(|field| editor.input(*field).focus_handle(cx).is_focused(window))
        });
        let place = self.focused_place(window, cx);
        let label = self.is_in_annotation_label(window, cx);
        let details = self.session.workflow.details().clone();
        let selected = self.selected().map(|(index, step)| (index, step.id));
        let Session {
            history, workflow, ..
        } = &mut self.session;
        let Some(about) = go(history, workflow) else {
            return;
        };
        let steps = self.session.workflow.steps();
        let is_there = |id: &StepId| steps.iter().any(|step| step.id == *id);
        let show = about
            .filter(is_there)
            .or(selected.map(|(_, id)| id).filter(is_there))
            .or_else(|| {
                let index = selected.map_or(0, |(index, _)| index);
                Some(steps.get(index).or(steps.last())?.id)
            });
        self.show_goal_again(cx);
        // Otherwise the fields stay, with any entry that is still blank.
        let mut current = self.session.workflow.details().clone();
        if current.parameters != details.parameters {
            self.show_inputs_again(cx);
            // What changes should be seen.
            self.inputs.is_open = true;
        }
        current.parameters.clone_from(&details.parameters);
        if current != details {
            self.show_details_again(cx);
            self.details.is_open = true;
        }
        if let Some(show) = show {
            self.show_changed(show, cx);
        }
        let field = field.filter(|field| {
            let is_of_gate = matches!(field, Field::GateName | Field::GateInstruction);
            let has_gate = |(_, step): (usize, &Step)| step.authored().approval_gate.is_some();
            !is_of_gate || self.selected().is_some_and(has_gate)
        });
        let place = place.and_then(|place| self.focus_of_place(place, cx));
        let focus = match (&self.editor, field) {
            _ if is_in_goal => self.goal.focus_handle(cx),
            _ if let Some(place) = place => place,
            (Some(editor), Some(field)) => editor.input(field).focus_handle(cx),
            _ if self.is_export_open() => self.export.focus().clone(),
            // For using it again.
            _ if self.undo_focus.is_focused(window) && self.session.history.last().is_some() => {
                self.undo_focus.clone()
            }
            _ if self.redo_focus.is_focused(window)
                && self.session.history.last_undone().is_some() =>
            {
                self.redo_focus.clone()
            }
            _ if let Some(focus) = self.annotation_focus(label, cx) => focus,
            _ => self.list_focus.clone(),
        };
        window.focus(&focus, cx);
        self.changed(cx);
    }

    /// Shows a step after its text, its events or what is around it changed.
    fn show_changed(&mut self, id: StepId, cx: &mut Context<Self>) {
        self.draft = None;
        self.text_edit = None;
        if self.editor.as_ref().is_some_and(|editor| editor.step == id) {
            self.edit_fields_of(id, cx);
            self.load_pictures(cx);
            self.show_annotations_again(cx);
            self.stay_with_selected();
            let steps = self.session.workflow.steps();
            if let Some(index) = steps.iter().position(|step| step.id == id) {
                self.scroll_list_to(index);
            }
        } else {
            self.editor = None;
            self.select(id, cx);
        }
    }
}

// What is on screen.
impl Review {
    /// Each only while there is something to undo or redo.
    pub(super) fn undo_buttons(&self, cx: &Context<Self>) -> Option<Div> {
        let history = &self.session.history;
        let undo = history.last().map(|kind| {
            let undo = cx.listener(|this, _, window, cx| this.undo(window, cx));
            let label = format!("Undo {}", name(kind));
            redaction::small(ui::secondary_button("undo", label, cx, undo))
                .aria_keyshortcuts("Meta+Z")
                .track_focus(&self.undo_focus)
                .debug_selector(|| "undo".into())
        });
        let redo = history.last_undone().map(|kind| {
            let redo = cx.listener(|this, _, window, cx| this.redo(window, cx));
            let label = format!("Redo {}", name(kind));
            redaction::small(ui::secondary_button("redo", label, cx, redo))
                .aria_keyshortcuts("Meta+Shift+Z")
                .track_focus(&self.redo_focus)
                .debug_selector(|| "redo".into())
        });
        if !self.can_undo() || (undo.is_none() && redo.is_none()) {
            return None;
        }
        let row = div().flex().flex_wrap().gap(px(8.));
        Some(row.children(undo).children(redo))
    }

    /// Where the step is in the guide and in the recording, and what can be done about that.
    pub(super) fn structure(&self, step: &Step, cx: &Context<Self>) -> Part {
        let colors = theme::colors(cx);
        let steps = self.session.workflow.steps();
        let id = step.id;
        let index = steps.iter().position(|step| step.id == id).unwrap_or(0);
        let place = format!(
            "Step {} of {} in the guide. {}.",
            index + 1,
            steps.len(),
            origin(step)
        );
        let section = div()
            .track_focus(&self.structure_focus)
            .flex()
            .flex_col()
            .gap(px(8.))
            .pt(px(16.))
            .border_t_1()
            .border_color(colors.border)
            .child(ui::heading("structure", 2, "Order and grouping"))
            .child(
                div()
                    .debug_selector(|| "place".into())
                    .child(text!(id = "place", place)),
            );
        let note = |name: &'static str, note: &'static str| {
            div()
                .text_color(colors.muted)
                .debug_selector(move || name.into())
                .child(text!(id = name, note))
        };
        if self.has_marked_areas() {
            let section = section.child(note(
                "structure-later",
                "Apply or cancel the redaction before changing this.",
            ));
            return self.structure_part(section);
        }

        let up = (index > 0).then(|| {
            cx.listener(|this: &mut Self, _: &gpui::ClickEvent, window, cx| {
                this.move_selected(-1, window, cx);
            })
        });
        let down = (index + 1 < steps.len()).then(|| {
            cx.listener(|this: &mut Self, _: &gpui::ClickEvent, window, cx| {
                this.move_selected(1, window, cx);
            })
        });
        let row = || div().flex().flex_wrap().gap(px(8.));
        let moves = row()
            .child(action("move-up", "Move up".into(), up, cx))
            .child(action("move-down", "Move down".into(), down, cx));

        let previous = index.checked_sub(1).and_then(|index| steps.get(index));
        let next = steps.get(index + 1);
        let pairs = [
            ("combine-previous", previous, previous.map(|p| (p.id, id))),
            ("combine-next", next, next.map(|n| (id, n.id))),
        ];
        let mut is_mixed = false;
        let mut needs_input = false;
        let combinations = pairs.map(|(selector, other, pair)| {
            let (other, (first, second)) = (other?, pair?);
            let can_combine = self.session.workflow.can_combine(first, second);
            is_mixed |= can_combine == Err(CannotCombine::OnlyOneRecorded);
            needs_input |= can_combine == Err(CannotCombine::NeedsInput);
            let combine = can_combine.is_ok().then(|| {
                cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| {
                    this.combine(first, second, window, cx);
                })
            });
            let label = format!("Combine with {}", other.id);
            Some(action(selector, label, combine, cx))
        });
        let combinations = row().children(combinations.into_iter().flatten());

        let splits = step.source_events.iter().enumerate().skip(1);
        let splits = splits.map(|(index, event)| {
            let event = *event;
            let split = cx.listener(move |this: &mut Self, _, window, cx| {
                this.split(id, event, window, cx);
            });
            redaction::small(ui::secondary_button(
                ("split", index),
                format!("Split before {event}"),
                cx,
                split,
            ))
            .debug_selector(move || format!("split-{index}"))
        });
        let split = if step.source_events.len() > 1 {
            row().children(splits)
        } else {
            row().child(action(
                "split",
                "Split".into(),
                None::<fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>,
                cx,
            ))
        };

        let add = cx.listener(move |this: &mut Self, _, window, cx| {
            this.add_after(id, window, cx);
        });
        let add = redaction::small(ui::secondary_button(
            "add-step",
            "Add step after this",
            cx,
            add,
        ))
        .debug_selector(|| "add-step".into());
        let section = section
            .child(moves)
            .child(combinations)
            .children(is_mixed.then(|| {
                note(
                    "mixed",
                    "A recorded step and a human-authored one cannot be combined, so that it stays \
                     clear what was recorded.",
                )
            }))
            .children(needs_input.then(|| {
                note(
                    "input-first",
                    "Say what to enter in a text entry before combining it.",
                )
            }))
            .child(split)
            .child(if step.source_events.len() > 1 {
                note(
                    "split-note",
                    "Splitting leaves the text and branch notes with the first part and the outcomes \
                     with the second. Check both.",
                )
            } else {
                note(
                    "split-note",
                    "Only a step with several recorded events can be split.",
                )
            })
            .child(add);
        self.structure_part(section)
    }

    fn structure_part(&self, section: Div) -> Part {
        let section: AnyElement = section.into_any_element();
        (Some(self.structure_focus.clone()), section)
    }
}

/// A small button that is unavailable if it would do nothing.
fn action(
    selector: &'static str,
    label: String,
    on_click: Option<impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static>,
    cx: &gpui::App,
) -> Stateful<Div> {
    match on_click {
        Some(on_click) => redaction::small(ui::secondary_button(selector, label, cx, on_click))
            .debug_selector(move || selector.into()),
        None => redaction::small(ui::unavailable_button(selector, label, cx))
            .debug_selector(move || format!("no-{selector}")),
    }
}

/// Whether a decision is about including a step rather than about its content.
pub fn is_exclusion(from: Decision, to: Decision) -> bool {
    from == Decision::Excluded || to == Decision::Excluded
}

#[cfg(test)]
impl Review {
    /// Combines the first two steps, moves them down and adds one before them.
    pub fn group_and_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<_> = self.session.workflow.steps().iter().map(|s| s.id).collect();
        self.combine(ids[0], ids[1], window, cx);
        self.move_selected(1, window, cx);
        self.add_after(ids[2], window, cx);
        self.select(ids[0], cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_positions_are_listed_in_ranges() {
        let list = |ids: &[u64]| ranges(&ids.iter().copied().map(EventId).collect::<Vec<_>>());
        assert_eq!(list(&[1, 3, 4, 5, 9]), "1, 3–5, 9");
        assert_eq!(list(&[2, 3]), "2–3");
    }
}
