//! What the user writes about the workflow as a whole, and the branch notes of a step. Most of it
//! is lists, to which the user adds one text field at a time.

use demonstral_model::{self as model, BranchNote, Kind, StepId};
use demonstral_storage::Session;
use gpui::{
    Context, Entity, FocusHandle, Focusable, FontWeight, SharedString, Subscription, Window, div,
    prelude::*, px, text,
};

use super::{Part, Review, field, inputs::InputPlace, origin_tag, redaction::small};
use crate::{
    text_input::{Edited, TextInput},
    theme::{self, TOKENS},
    ui,
};

const HUMAN: &str = "Human-authored";
const UNSPECIFIED: &str = "Unspecified";

/// Something the user can write about the workflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Detail {
    Trigger,
    Prerequisites,
    Assumptions,
    Permissions,
    Limitations,
    Success,
    Verification,
    Questions,
}

impl Detail {
    const ALL: [Self; 8] = [
        Self::Trigger,
        Self::Prerequisites,
        Self::Assumptions,
        Self::Permissions,
        Self::Limitations,
        Self::Success,
        Self::Verification,
        Self::Questions,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Trigger => "Trigger and context",
            Self::Prerequisites => "Prerequisites",
            Self::Assumptions => "App and version assumptions",
            Self::Permissions => "Required permissions",
            Self::Limitations => "Known limitations",
            Self::Success => "Final success criterion",
            Self::Verification => "Manual verification",
            Self::Questions => "Unresolved questions",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Trigger => "When or why to start this workflow.",
            Self::Prerequisites => "What has to be in place first.",
            Self::Assumptions => "Such as “Safari 26”.",
            Self::Permissions => "What an agent needs to be allowed to do. This grants nothing.",
            Self::Limitations => "What the workflow does not cover.",
            Self::Success => "How to tell that the whole task worked.",
            Self::Verification => "What a person should check at the end.",
            Self::Questions => "What you do not know. The export counts these as unresolved.",
        }
    }

    /// What one entry of a list is called. `None` if there is only one text.
    fn entry(self) -> Option<&'static str> {
        match self {
            Self::Trigger | Self::Success => None,
            Self::Prerequisites => Some("prerequisite"),
            Self::Assumptions => Some("assumption"),
            Self::Permissions => Some("permission"),
            Self::Limitations => Some("limitation"),
            Self::Verification => Some("check"),
            Self::Questions => Some("question"),
        }
    }

    fn read(self, details: &model::Details) -> Vec<&str> {
        match self {
            Self::Trigger => details.trigger.as_deref().into_iter().collect(),
            Self::Success => details.success_criterion.as_deref().into_iter().collect(),
            Self::Prerequisites => strs(&details.prerequisites),
            Self::Assumptions => strs(&details.assumptions),
            Self::Permissions => strs(&details.permissions),
            Self::Limitations => strs(&details.limitations),
            Self::Verification => strs(&details.verification),
            Self::Questions => strs(&details.questions),
        }
    }

    /// Blank texts are tidied up by the model.
    fn write(self, details: &mut model::Details, mut texts: Vec<String>) {
        match self {
            Self::Trigger => details.trigger = texts.pop(),
            Self::Success => details.success_criterion = texts.pop(),
            Self::Prerequisites => details.prerequisites = texts,
            Self::Assumptions => details.assumptions = texts,
            Self::Permissions => details.permissions = texts,
            Self::Limitations => details.limitations = texts,
            Self::Verification => details.verification = texts,
            Self::Questions => details.questions = texts,
        }
    }
}

fn strs(list: &[String]) -> Vec<&str> {
    list.iter().map(String::as_str).collect()
}

/// The fields for all details, and whether they are shown.
pub(super) struct Details {
    pub is_open: bool,
    toggle_focus: FocusHandle,
    /// In the order of `Detail::ALL`.
    lists: Vec<List>,
}

/// The fields of one list. What is blank is on screen only.
pub(super) struct List {
    pub rows: Vec<Row>,
    pub add_focus: FocusHandle,
}

/// The fields of one entry.
pub(super) struct Row {
    pub inputs: Vec<Entity<TextInput>>,
    pub remove_focus: FocusHandle,
    _edits: Vec<Subscription>,
}

impl List {
    pub fn new(rows: Vec<Row>, cx: &Context<Review>) -> Self {
        Self {
            rows,
            add_focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// The texts of each entry.
    pub fn texts(&self, cx: &Context<Review>) -> Vec<Vec<String>> {
        let read = |input: &Entity<TextInput>| input.read(cx).text().to_string();
        let rows = self.rows.iter();
        rows.map(|row| row.inputs.iter().map(read).collect())
            .collect()
    }

    pub fn add(&mut self, row: Row, window: &mut Window, cx: &mut Context<Review>) {
        window.focus(&row.inputs[0].focus_handle(cx), cx);
        self.rows.push(row);
        cx.notify();
    }

    /// `names` gives the names of the fields from the number of an entry.
    pub fn remove(
        &mut self,
        index: usize,
        names: impl Fn(usize) -> Vec<String>,
        window: &mut Window,
        cx: &mut Context<Review>,
    ) {
        self.rows.remove(index);
        for (index, row) in self.rows.iter().enumerate().skip(index) {
            for (input, name) in row.inputs.iter().zip(names(index + 1)) {
                input.update(cx, |input, _| input.set_label(name));
            }
        }
        window.focus(&self.add_focus, cx);
        cx.notify();
    }
}

impl Row {
    /// One field for each name and text. `on_edit` gets the index of the field.
    pub fn new<'a>(
        fields: impl IntoIterator<Item = (String, &'a str)>,
        on_edit: impl Fn(&mut Review, usize, &mut Context<Review>) + Clone + 'static,
        cx: &mut Context<Review>,
    ) -> Self {
        let mut inputs = Vec::new();
        let mut edits = Vec::new();
        for (index, (name, text)) in fields.into_iter().enumerate() {
            let input = cx.new(|cx| TextInput::wrapped(name, text, cx));
            let on_edit = on_edit.clone();
            edits.push(cx.subscribe(&input, move |this, _, _: &Edited, cx| {
                on_edit(this, index, cx);
            }));
            inputs.push(input);
        }
        Self {
            inputs,
            remove_focus: cx.focus_handle().tab_stop(true),
            _edits: edits,
        }
    }
}

fn numbered(entry: &str, number: usize) -> String {
    let mut name = format!("{entry} {number}");
    name[..1].make_ascii_uppercase();
    name
}

fn detail_row(detail: Detail, number: usize, text: &str, cx: &mut Context<Review>) -> Row {
    let name = match detail.entry() {
        Some(entry) => numbered(entry, number),
        None => detail.label().into(),
    };
    Row::new(
        [(name, text)],
        move |this, _, cx| this.write_detail(detail, Kind::Typing(detail.label()), cx),
        cx,
    )
}

impl Details {
    pub fn new(details: &model::Details, is_open: bool, cx: &mut Context<Review>) -> Self {
        let lists = Detail::ALL.map(|detail| {
            let mut texts = detail.read(details);
            if texts.is_empty() && detail.entry().is_none() {
                texts.push("");
            }
            let texts = texts.into_iter().enumerate();
            let rows = texts.map(|(index, text)| detail_row(detail, index + 1, text, cx));
            let rows = rows.collect();
            List::new(rows, cx)
        });
        Self {
            is_open,
            toggle_focus: cx.focus_handle().tab_stop(true),
            lists: lists.into(),
        }
    }
}

fn note_names(number: usize) -> Vec<String> {
    vec![
        format!("Branch note {number}: if"),
        format!("Branch note {number}: then"),
    ]
}

fn note_row(step: StepId, number: usize, note: &BranchNote, cx: &mut Context<Review>) -> Row {
    let texts = [&*note.condition, &note.outcome];
    let fields = note_names(number).into_iter().zip(texts);
    let on_edit = move |this: &mut Review, index: usize, cx: &mut Context<Review>| {
        let kind = Kind::Typing(["branch-if", "branch-then"][index]);
        this.write_notes(step, kind, cx);
    };
    Row::new(fields, on_edit, cx)
}

/// The fields for the branch notes of a step.
pub(super) fn note_list(step: &model::Step, cx: &mut Context<Review>) -> List {
    let notes = step.authored().branch_notes.iter().enumerate();
    let rows = notes.map(|(index, note)| note_row(step.id, index + 1, note, cx));
    let rows = rows.collect();
    List::new(rows, cx)
}

/// A field that is found again after all of them were made anew.
#[derive(Clone, Copy)]
pub(super) enum Place {
    Detail { detail: Detail, row: usize },
    Note { row: usize, input: usize },
    Input(InputPlace),
}

impl List {
    /// The entry and the field in it that has the focus.
    pub fn focused(&self, window: &Window, cx: &Context<Review>) -> Option<(usize, usize)> {
        self.rows.iter().enumerate().find_map(|(row, entry)| {
            let mut inputs = entry.inputs.iter();
            let input = inputs.position(|input| input.focus_handle(cx).is_focused(window))?;
            Some((row, input))
        })
    }

    /// A field, or the button to add one if it is gone.
    pub fn focus_of(&self, row: usize, input: usize, cx: &Context<Review>) -> FocusHandle {
        match self.rows.get(row) {
            Some(row) => row.inputs[input].focus_handle(cx),
            None => self.add_focus.clone(),
        }
    }
}

impl Review {
    /// The detail or branch note in which the user is typing.
    pub(super) fn focused_place(&self, window: &Window, cx: &Context<Self>) -> Option<Place> {
        let note = || {
            let (row, input) = self.editor.as_ref()?.notes.focused(window, cx)?;
            Some(Place::Note { row, input })
        };
        let mut details = Detail::ALL.into_iter().zip(&self.details.lists);
        details
            .find_map(|(detail, list)| {
                let (row, _) = list.focused(window, cx)?;
                Some(Place::Detail { detail, row })
            })
            .or_else(note)
            .or_else(|| self.focused_input(window, cx))
    }

    pub(super) fn focus_of_place(&self, place: Place, cx: &Context<Self>) -> Option<FocusHandle> {
        match place {
            Place::Detail { detail, row } => {
                let list = &self.details.lists[detail as usize];
                Some(list.focus_of(row, 0, cx))
            }
            Place::Note { row, input } => {
                let editor = self.editor.as_ref()?;
                Some(editor.notes.focus_of(row, input, cx))
            }
            Place::Input(place) => Some(self.focus_of_input(place, cx)),
        }
    }

    fn write_detail(&mut self, detail: Detail, kind: Kind, cx: &mut Context<Self>) {
        let texts = self.details.lists[detail as usize].texts(cx).concat();
        let Session {
            history, workflow, ..
        } = &mut self.session;
        if history.change(workflow, kind, None, |workflow| {
            workflow.edit_details(|details| detail.write(details, texts))
        }) {
            self.changed(cx);
        }
    }

    fn write_notes(&mut self, step: StepId, kind: Kind, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_ref().filter(|editor| editor.step == step) else {
            return;
        };
        let texts = editor.notes.texts(cx).into_iter();
        let notes = texts.map(|row| {
            let mut texts = row.into_iter();
            BranchNote {
                condition: texts.next().unwrap_or_default(),
                outcome: texts.next().unwrap_or_default(),
            }
        });
        let notes = notes.collect();
        self.edit(step, kind, |step| step.branch_notes = notes, cx);
    }

    fn written_details(&self) -> usize {
        let details = self.session.workflow.details();
        let all = Detail::ALL.iter();
        all.filter(|detail| !detail.read(details).is_empty())
            .count()
    }

    /// Nothing that will be exported should be easy to overlook.
    pub fn open_written_details(&mut self) {
        self.details.is_open |= self.written_details() > 0;
        let workflow = &self.session.workflow;
        self.inputs.is_open |=
            !workflow.details().parameters.is_empty() || !workflow.parameter_problems().is_empty();
    }

    /// The fields for the workflow as a whole besides the goal, or only the button to show them.
    pub(super) fn details_parts(&self, cx: &Context<Self>) -> Vec<Part> {
        let is_open = self.details.is_open;
        let written = self.written_details();
        let toggle = cx.listener(|this: &mut Self, _, _, cx| {
            this.details.is_open = !this.details.is_open;
            cx.notify();
        });
        let action = if is_open { "Hide" } else { "Show" };
        let button = ui::secondary_button(
            "toggle-details",
            format!("{action} workflow details"),
            cx,
            toggle,
        );
        let button = small(button)
            .aria_expanded(is_open)
            .track_focus(&self.details.toggle_focus)
            .debug_selector(|| "toggle-details".into());
        let summary = format!("{written} of {} written", Detail::ALL.len());
        let toggle = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(button)
            .child(
                div()
                    .text_size(px(TOKENS.type_size.caption))
                    .text_color(theme::colors(cx).muted)
                    .child(text!(id = "summary", summary)),
            );
        let toggle_focus = Some(self.details.toggle_focus.clone());
        let mut parts = vec![(toggle_focus, toggle.into_any_element())];
        if is_open {
            for detail in Detail::ALL {
                parts.extend(self.detail_parts(detail, cx));
            }
        }
        parts
    }

    fn detail_parts(&self, detail: Detail, cx: &Context<Self>) -> Vec<Part> {
        let list = &self.details.lists[detail as usize];
        let is_empty = detail.read(self.session.workflow.details()).is_empty();
        let origin = if is_empty { UNSPECIFIED } else { HUMAN };
        let (label, hint) = (detail.label(), detail.hint());
        let Some(entry) = detail.entry() else {
            let selector = match detail {
                Detail::Trigger => "field-trigger",
                _ => "field-success",
            };
            let input = &list.rows[0].inputs[0];
            return vec![field(label, Some(hint), Some(origin), selector, input, cx)];
        };
        let mut parts = vec![(
            None,
            list_heading(label, hint, origin, cx).into_any_element(),
        )];
        for (index, row) in list.rows.iter().enumerate() {
            let name = numbered(entry, index + 1);
            let selector = format!("field-{entry}-{index}");
            parts.push(field(name, None, None, selector, &row.inputs[0], cx));
            let remove = cx.listener(move |this: &mut Self, _, window, cx| {
                let names = |number| vec![numbered(entry, number)];
                let list = &mut this.details.lists[detail as usize];
                list.remove(index, names, window, cx);
                this.write_detail(detail, Kind::Edit, cx);
            });
            parts.push(remove_part(row, entry, index, remove, cx));
        }
        let add = cx.listener(move |this: &mut Self, _, window, cx| {
            this.session.history.end_typing();
            let number = this.details.lists[detail as usize].rows.len() + 1;
            let row = detail_row(detail, number, "", cx);
            this.details.lists[detail as usize].add(row, window, cx);
        });
        parts.push(add_part(list, entry, add, cx));
        parts
    }

    /// The branch notes of the selected step.
    pub(super) fn note_parts(&self, cx: &Context<Self>) -> Vec<Part> {
        const ENTRY: &str = "branch note";
        let Some(editor) = &self.editor else {
            return Vec::new();
        };
        let heading = list_heading(
            "Branch notes (optional)",
            "What to do or expect if something else happens. The recorded action, its time and \
             its evidence stay as they are.",
            "Human-authored, not observed",
            cx,
        );
        let mut parts = vec![(None, heading.into_any_element())];
        for (index, row) in editor.notes.rows.iter().enumerate() {
            let hints = [
                "Such as “No slot is free”.",
                "Such as “Choose another date”.",
            ];
            let names = note_names(index + 1).into_iter().zip(["if", "then"]);
            for ((name, part), (input, hint)) in names.zip(row.inputs.iter().zip(hints)) {
                let selector = format!("field-branch-{part}-{index}");
                let origin = Some("Human-authored, not observed");
                parts.push(field(name, Some(hint), origin, selector, input, cx));
            }
            let remove = cx.listener(move |this: &mut Self, _, window, cx| {
                let Some(editor) = &mut this.editor else {
                    return;
                };
                editor.notes.remove(index, note_names, window, cx);
                let step = editor.step;
                this.write_notes(step, Kind::Edit, cx);
            });
            parts.push(remove_part(row, ENTRY, index, remove, cx));
        }
        let add = cx.listener(|this: &mut Self, _, window, cx| {
            let Some(editor) = &mut this.editor else {
                return;
            };
            this.session.history.end_typing();
            let number = editor.notes.rows.len() + 1;
            let row = note_row(editor.step, number, &BranchNote::default(), cx);
            editor.notes.add(row, window, cx);
        });
        parts.push(add_part(&editor.notes, ENTRY, add, cx));
        parts
    }
}

pub(super) fn list_heading(
    label: &'static str,
    hint: &'static str,
    origin: &'static str,
    cx: &Context<Review>,
) -> impl IntoElement {
    let colors = theme::colors(cx);
    div()
        .id(label)
        .pt(px(8.))
        .border_t_1()
        .border_color(colors.border)
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(8.))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(text!(id = "label", label)),
                )
                .child(origin_tag(origin, cx)),
        )
        .child(
            div()
                .text_size(px(TOKENS.type_size.caption))
                .text_color(colors.muted)
                .child(text!(id = "hint", hint)),
        )
}

pub(super) type OnClick = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>;

fn remove_part(
    row: &Row,
    entry: &'static str,
    index: usize,
    remove: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    cx: &Context<Review>,
) -> Part {
    let label = format!("Remove {entry} {}", index + 1);
    let id = ("remove", row.inputs[0].entity_id());
    list_button(id, label, &row.remove_focus, Box::new(remove), cx)
}

fn add_part(
    list: &List,
    entry: &'static str,
    add: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    cx: &Context<Review>,
) -> Part {
    let label = format!("Add {entry}");
    let id = SharedString::from(label.clone());
    list_button(id, label, &list.add_focus, Box::new(add), cx)
}

pub(super) fn list_button(
    id: impl Into<gpui::ElementId>,
    label: String,
    focus: &FocusHandle,
    on_click: OnClick,
    cx: &Context<Review>,
) -> Part {
    // Such as "add-branch-note" and "remove-question-1".
    let selector = label.to_lowercase().replace(' ', "-");
    let button = small(ui::secondary_button(id, label, cx, on_click))
        .track_focus(focus)
        .debug_selector(move || selector);
    let element = div().flex().child(button);
    (Some(focus.clone()), element.into_any_element())
}
