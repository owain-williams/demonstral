//! The named inputs of the workflow, and linking a text entry to one. The model calls them
//! parameters.

use demonstral_model::{Flaw, Kind, Parameter, ParameterProblem, ParameterType, Step, StepId};
use demonstral_storage::Session;
use gpui::{
    Context, Div, Entity, FocusHandle, Focusable, FontWeight, Role, SharedString, Stateful,
    Subscription, Toggled, Window, div, prelude::*, px, text,
};

use super::{
    Field, Part, Review, checkbox,
    details::{List, Place, Row, list_button, list_heading},
    field,
    redaction::small,
};
use crate::{
    text_input::{Edited, TextInput},
    theme::{self, TOKENS},
    ui,
};

fn type_name(kind: ParameterType) -> &'static str {
    match kind {
        ParameterType::Text => "Text",
        ParameterType::Number => "Number",
        ParameterType::Date => "Date",
        ParameterType::Time => "Time",
        ParameterType::Choice => "Choice",
        ParameterType::YesNo => "Yes/no",
    }
}

/// A text of an input that has one field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InputText {
    Name,
    Description,
    Example,
}

impl InputText {
    const ALL: [Self; 3] = [Self::Name, Self::Description, Self::Example];

    fn name(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Description => "description",
            Self::Example => "example",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Name => "Such as “date”. Steps refer to it as {{date}}.",
            Self::Description => "What the value is, and in what form.",
            Self::Example => "Optional. Exported as it is, so never a password or another secret.",
        }
    }

    fn of(self, parameter: &mut Parameter) -> &mut String {
        match self {
            Self::Name => &mut parameter.name,
            Self::Description => &mut parameter.description,
            Self::Example => &mut parameter.example,
        }
    }

    fn label(self, index: usize) -> String {
        format!("Input {} {}", index + 1, self.name())
    }
}

/// The controls for all inputs, and whether they are shown.
pub(super) struct Inputs {
    pub is_open: bool,
    toggle_focus: FocusHandle,
    add_focus: FocusHandle,
    /// Around the buttons to link a text entry.
    link_focus: FocusHandle,
    /// In the order of the workflow's parameters.
    entries: Vec<Entry>,
    /// The input that was typed in last. Typing in another one is a change of its own.
    typed_in: Option<usize>,
}

/// The controls for one input.
struct Entry {
    /// In the order of `InputText::ALL`.
    texts: [Entity<TextInput>; 3],
    options: List,
    type_focus: FocusHandle,
    required_focus: FocusHandle,
    safe_focus: FocusHandle,
    update_focus: FocusHandle,
    remove_focus: FocusHandle,
    _edits: [Subscription; 3],
}

impl Inputs {
    pub fn new(parameters: &[Parameter], is_open: bool, cx: &mut Context<Review>) -> Self {
        let entries = parameters.iter().enumerate();
        let entries = entries.map(|(index, parameter)| Entry::new(index, parameter, cx));
        Self {
            entries: entries.collect(),
            is_open,
            toggle_focus: cx.focus_handle().tab_stop(true),
            add_focus: cx.focus_handle().tab_stop(true),
            link_focus: cx.focus_handle(),
            typed_in: None,
        }
    }
}

impl Entry {
    fn new(index: usize, parameter: &Parameter, cx: &mut Context<Review>) -> Self {
        let mut parameter = parameter.clone();
        let texts = InputText::ALL.map(|which| {
            let text = which.of(&mut parameter);
            cx.new(|cx| TextInput::wrapped(which.label(index), text, cx))
        });
        let edits = InputText::ALL.map(|which| {
            let input = &texts[which as usize];
            cx.subscribe(input, move |this, input, _: &Edited, cx| {
                let text = input.read(cx).text().to_string();
                let edit = |parameter: &mut Parameter| *which.of(parameter) = text;
                this.edit_input(index, Kind::Typing(which.name()), edit, cx);
            })
        });
        let options = parameter.options.iter().enumerate();
        let options = options.map(|(row, option)| option_row(index, row, option, cx));
        let options = options.collect();
        let tab_stop = || cx.focus_handle().tab_stop(true);
        Self {
            texts,
            type_focus: cx.focus_handle(),
            required_focus: tab_stop(),
            safe_focus: tab_stop(),
            update_focus: tab_stop(),
            remove_focus: tab_stop(),
            options: List::new(options, cx),
            _edits: edits,
        }
    }
}

fn option_name(index: usize, number: usize) -> String {
    format!("Input {} option {number}", index + 1)
}

fn option_row(index: usize, row: usize, option: &str, cx: &mut Context<Review>) -> Row {
    Row::new(
        [(option_name(index, row + 1), option)],
        move |this, _, cx| this.write_options(index, Kind::Typing("option"), cx),
        cx,
    )
}

/// A field that is found again after all of them were made anew.
#[derive(Clone, Copy)]
pub(super) enum InputPlace {
    Text(usize, InputText),
    Option(usize, usize),
}

// What the user does.
impl Review {
    pub(super) fn show_inputs_again(&mut self, cx: &mut Context<Self>) {
        let parameters = &self.session.workflow.details().parameters;
        self.inputs = Inputs::new(parameters, self.inputs.is_open, cx);
    }

    pub(super) fn focused_input(&self, window: &Window, cx: &Context<Self>) -> Option<Place> {
        let mut entries = self.inputs.entries.iter().enumerate();
        entries.find_map(|(index, entry)| {
            let mut texts = InputText::ALL.into_iter();
            let text = texts.find(|text| {
                let input = &entry.texts[*text as usize];
                input.focus_handle(cx).is_focused(window)
            });
            let place = match text {
                Some(text) => InputPlace::Text(index, text),
                None => InputPlace::Option(index, entry.options.focused(window, cx)?.0),
            };
            Some(Place::Input(place))
        })
    }

    /// The field, or the button to add an input if it is gone.
    pub(super) fn focus_of_input(&self, place: InputPlace, cx: &Context<Self>) -> FocusHandle {
        let (InputPlace::Text(index, _) | InputPlace::Option(index, _)) = place;
        let Some(entry) = self.inputs.entries.get(index) else {
            return self.inputs.add_focus.clone();
        };
        match place {
            InputPlace::Text(_, text) => entry.texts[text as usize].focus_handle(cx),
            InputPlace::Option(_, row) => entry.options.focus_of(row, 0, cx),
        }
    }

    fn edit_input(
        &mut self,
        index: usize,
        kind: Kind,
        edit: impl FnOnce(&mut Parameter),
        cx: &mut Context<Self>,
    ) {
        let Session {
            history, workflow, ..
        } = &mut self.session;
        if self.inputs.typed_in.replace(index) != Some(index) {
            history.end_typing();
        }
        if history.change(workflow, kind, None, |workflow| {
            workflow.edit_parameter(index, edit)
        }) {
            self.changed(cx);
        }
    }

    fn write_options(&mut self, index: usize, kind: Kind, cx: &mut Context<Self>) {
        let options = self.inputs.entries[index].options.texts(cx).concat();
        self.edit_input(index, kind, |parameter| parameter.options = options, cx);
    }

    fn add_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Session {
            history, workflow, ..
        } = &mut self.session;
        history.change(workflow, Kind::Edit, None, |workflow| {
            workflow.edit_details(|details| details.parameters.push(Parameter::default()))
        });
        self.show_inputs_again(cx);
        self.inputs.is_open = true;
        if let Some(entry) = self.inputs.entries.last() {
            window.focus(&entry.texts[0].focus_handle(cx), cx);
        }
        self.changed(cx);
    }

    fn remove_input(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Session {
            history, workflow, ..
        } = &mut self.session;
        if index >= workflow.details().parameters.len() {
            return;
        }
        history.change(workflow, Kind::Edit, None, |workflow| {
            workflow.edit_details(|details| drop(details.parameters.remove(index)))
        });
        self.show_inputs_again(cx);
        window.focus(&self.inputs.add_focus, cx);
        self.changed(cx);
    }

    /// Makes the steps follow a new name.
    fn update_references(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Session {
            history, workflow, ..
        } = &mut self.session;
        if !history.change(workflow, Kind::Edit, None, |workflow| {
            workflow.update_references(index)
        }) {
            return;
        }
        // The button is gone.
        let name = InputPlace::Text(index, InputText::Name);
        window.focus(&self.focus_of_input(name, cx), cx);
        self.show_goal_again(cx);
        self.show_details_again(cx);
        if let Some(step) = self.editor.as_ref().map(|editor| editor.step) {
            self.edit_fields_of(step, cx);
        }
        self.changed(cx);
    }

    fn link(&mut self, id: StepId, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Session {
            history, workflow, ..
        } = &mut self.session;
        if !history.change(workflow, Kind::Edit, Some(id), |workflow| {
            workflow.link(id, index)
        }) {
            return;
        }
        self.edit_fields_of(id, cx);
        if let Some(editor) = &self.editor {
            let instruction = editor.input(Field::Instruction).focus_handle(cx);
            window.focus(&instruction, cx);
        }
        self.changed(cx);
    }
}

// What is on screen.
impl Review {
    /// What prevents an export, or that nothing does.
    pub fn input_summary(&self) -> String {
        let problems = self.session.workflow.parameter_problems();
        if problems.is_empty() {
            return "Every input is complete, and every name in double braces is an input.".into();
        }
        let problems: Vec<_> = problems.iter().map(ToString::to_string).collect();
        problems.join(" ")
    }

    /// The controls for the inputs, or only the button to show them.
    pub(super) fn input_parts(&self, cx: &Context<Self>) -> Vec<Part> {
        let inputs = &self.inputs;
        let toggle = cx.listener(|this: &mut Self, _, _, cx| {
            this.inputs.is_open = !this.inputs.is_open;
            cx.notify();
        });
        let label = if inputs.is_open {
            "Hide inputs"
        } else {
            "Show inputs"
        };
        let button = small(ui::secondary_button("toggle-inputs", label, cx, toggle))
            .aria_expanded(inputs.is_open)
            .track_focus(&inputs.toggle_focus)
            .debug_selector(|| "toggle-inputs".into());
        let problems = self.session.workflow.parameter_problems();
        let count = match inputs.entries.len() {
            0 => "none".into(),
            count => count.to_string(),
        };
        let summary = match problems.len() {
            0 => count,
            problems => format!("{count} · ! {problems} to fix"),
        };
        let colors = theme::colors(cx);
        let toggle = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(button)
            .child(
                div()
                    .text_size(px(TOKENS.type_size.caption))
                    .text_color(colors.muted)
                    .child(text!(id = "input-count", summary)),
            );
        let mut parts = vec![(Some(inputs.toggle_focus.clone()), toggle.into_any_element())];
        if !inputs.is_open {
            return parts;
        }

        let heading = list_heading(
            "Inputs",
            "Values that change each time. Write {{name}} in a step where one is used. Never \
             enter a password, card number or other secret here: everything in an input is \
             exported.",
            "Human-authored",
            cx,
        );
        let unknown = problems.iter().filter_map(|problem| match problem {
            ParameterProblem::Unknown(..) => Some(problem.to_string()),
            ParameterProblem::Flawed(..) => None,
        });
        let unknown: Vec<_> = unknown.collect();
        let has_unknown = !unknown.is_empty();
        let heading = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading)
            .when(has_unknown, |part| {
                part.child(messages("unknown-inputs", unknown))
            });
        parts.push((None, heading.into_any_element()));
        let parameters = &self.session.workflow.details().parameters;
        for (index, (entry, parameter)) in inputs.entries.iter().zip(parameters).enumerate() {
            parts.extend(self.input_entry(index, entry, parameter, cx));
        }
        let add = cx.listener(|this: &mut Self, _, window, cx| this.add_input(window, cx));
        let add = Box::new(add);
        parts.push(list_button(
            "add-input",
            "Add input".into(),
            &inputs.add_focus,
            add,
            cx,
        ));
        parts
    }

    fn input_entry(
        &self,
        index: usize,
        entry: &Entry,
        parameter: &Parameter,
        cx: &Context<Self>,
    ) -> Vec<Part> {
        let colors = theme::colors(cx);
        let workflow = &self.session.workflow;
        let number = index + 1;
        let id = |name: &str| SharedString::from(format!("input-{name}-{index}"));
        let flaws = workflow.flaws(index);
        let flaws: Vec<_> = flaws.iter().map(Flaw::to_string).collect();
        let heading = div()
            .pt(px(8.))
            .border_t_1()
            .border_color(colors.border)
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(ui::heading(id("heading"), 3, format!("Input {number}")))
            .when(!flaws.is_empty(), |part| {
                part.child(messages(id("flaws"), flaws))
            });
        let text = |which: InputText| {
            field(
                which.label(index),
                Some(which.hint()),
                None,
                format!("field-input-{}-{index}", which.name()),
                &entry.texts[which as usize],
                cx,
            )
        };
        let mut parts = vec![(None, heading.into_any_element()), text(InputText::Name)];

        if let Some(former) = workflow.outdated_reference(index) {
            let about = format!("The workflow still says {{{{{former}}}}}.");
            let update = cx.listener(move |this: &mut Self, _, window, cx| {
                this.update_references(index, window, cx);
            });
            let is_usable = !workflow
                .flaws(index)
                .iter()
                .any(|flaw| matches!(flaw, Flaw::NoName | Flaw::InvalidName | Flaw::DuplicateName));
            let button = is_usable.then(|| {
                let label = format!("Change to {}", parameter.reference());
                small(ui::secondary_button(id("update"), label, cx, update))
                    .track_focus(&entry.update_focus)
                    .self_start()
                    .debug_selector(move || format!("update-input-{number}"))
            });
            let element = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(text!(id = "outdated", about))
                .children(button);
            let focus = Some(entry.update_focus.clone());
            parts.push((focus, element.into_any_element()));
        }

        parts.push(self.type_choice(index, entry, parameter.kind, cx));
        if parameter.kind == ParameterType::Choice {
            parts.extend(self.option_parts(index, &entry.options, cx));
        }
        let required = cx.listener(move |this: &mut Self, _, _, cx| {
            let toggle = |parameter: &mut Parameter| parameter.is_required ^= true;
            this.edit_input(index, Kind::Edit, toggle, cx);
        });
        let required = checkbox(
            id("required"),
            format!("Input {number} is required"),
            parameter.is_required,
            &entry.required_focus,
            cx,
            required,
        );
        let focus = Some(entry.required_focus.clone());
        parts.push((focus, required.into_any_element()));
        parts.extend([text(InputText::Description), text(InputText::Example)]);
        if !parameter.example.is_empty() {
            let safe = cx.listener(move |this: &mut Self, _, _, cx| {
                let toggle = |parameter: &mut Parameter| parameter.is_example_safe ^= true;
                this.edit_input(index, Kind::Edit, toggle, cx);
            });
            let safe = checkbox(
                id("safe"),
                "This example is not private and is safe to share",
                parameter.is_example_safe,
                &entry.safe_focus,
                cx,
                safe,
            );
            let focus = Some(entry.safe_focus.clone());
            parts.push((focus, safe.into_any_element()));
        }
        let remove = cx.listener(move |this: &mut Self, _, window, cx| {
            this.remove_input(index, window, cx);
        });
        parts.push(list_button(
            id("remove"),
            format!("Remove input {number}"),
            &entry.remove_focus,
            Box::new(remove),
            cx,
        ));
        parts
    }

    fn type_choice(
        &self,
        index: usize,
        entry: &Entry,
        current: ParameterType,
        cx: &Context<Self>,
    ) -> Part {
        let colors = theme::colors(cx);
        let buttons = ParameterType::ALL.map(|kind| {
            let name = type_name(kind);
            let is_current = kind == current;
            let choose = cx.listener(move |this: &mut Self, _, _, cx| {
                let choose = |parameter: &mut Parameter| parameter.kind = kind;
                this.edit_input(index, Kind::Edit, choose, cx);
            });
            let label = if is_current {
                format!("✓ {name}")
            } else {
                name.into()
            };
            let toggled = if is_current {
                Toggled::True
            } else {
                Toggled::False
            };
            small(ui::secondary_button(name, label, cx, choose))
                .role(Role::RadioButton)
                .aria_label(name)
                .aria_toggled(toggled)
                .when(is_current, |button| {
                    button
                        .bg(colors.selected_background)
                        .border_color(colors.link)
                        .font_weight(FontWeight::BOLD)
                })
                .debug_selector(move || format!("input-type-{index}-{name}"))
        });
        let label = format!("Input {} type", index + 1);
        let element = div()
            .id(SharedString::from(format!("input-type-{index}")))
            .role(Role::RadioGroup)
            .aria_label(label.clone())
            .track_focus(&entry.type_focus)
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(text!(id = "label", label)),
            )
            .child(div().flex().flex_wrap().gap(px(8.)).children(buttons));
        (Some(entry.type_focus.clone()), element.into_any_element())
    }

    fn option_parts(&self, index: usize, options: &List, cx: &Context<Self>) -> Vec<Part> {
        let number = index + 1;
        let mut parts = Vec::new();
        for (row, option) in options.rows.iter().enumerate() {
            let name = option_name(index, row + 1);
            let selector = format!("field-input-option-{index}-{row}");
            parts.push(field(name, None, None, selector, &option.inputs[0], cx));
            let remove = cx.listener(move |this: &mut Self, _, window, cx| {
                let names = |number| vec![option_name(index, number)];
                let options = &mut this.inputs.entries[index].options;
                options.remove(row, names, window, cx);
                this.write_options(index, Kind::Edit, cx);
            });
            parts.push(list_button(
                ("remove-option", option.inputs[0].entity_id()),
                format!("Remove option {} of input {number}", row + 1),
                &option.remove_focus,
                Box::new(remove),
                cx,
            ));
        }
        let add = cx.listener(move |this: &mut Self, _, window, cx| {
            this.session.history.end_typing();
            let row = this.inputs.entries[index].options.rows.len();
            let row = option_row(index, row, "", cx);
            this.inputs.entries[index].options.add(row, window, cx);
        });
        let label = format!("Add option to input {number}");
        parts.push(list_button(
            SharedString::from(label.clone()),
            label,
            &options.add_focus,
            Box::new(add),
            cx,
        ));
        parts
    }

    /// Links a text entry to an input, so that nobody has to write down what was typed.
    pub(super) fn link_part(&self, step: &Step, cx: &Context<Self>) -> Part {
        let workflow = &self.session.workflow;
        let id = step.id;
        let parameters = workflow.details().parameters.iter().enumerate();
        let links = parameters.filter(|(index, _)| workflow.can_link(id, *index));
        let links = links.map(|(index, parameter)| {
            let link = cx.listener(move |this: &mut Self, _, window, cx| {
                this.link(id, index, window, cx);
            });
            let label = format!("Use {}", parameter.reference());
            small(ui::secondary_button(("link", index), label, cx, link))
                .debug_selector(move || format!("link-input-{}", index + 1))
        });
        let new = cx.listener(|this: &mut Self, _, window, cx| this.add_input(window, cx));
        let new = small(ui::secondary_button("new-input", "New input", cx, new))
            .debug_selector(|| "new-input".into());
        let element = div()
            .track_focus(&self.inputs.link_focus)
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(TOKENS.type_size.caption))
                    .text_color(theme::colors(cx).muted)
                    .child(text!(
                        "If the value changes each time, use a named input for it."
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(links)
                    .child(new),
            );
        let focus = self.inputs.link_focus.clone();
        (Some(focus), element.into_any_element())
    }
}

/// What has to be put right, line by line.
fn messages(id: impl Into<SharedString>, lines: Vec<String>) -> Stateful<Div> {
    let id = id.into();
    let selector = id.to_string();
    div()
        .id(id)
        .role(Role::List)
        .debug_selector(move || selector)
        .children(lines.into_iter().enumerate().map(|(index, line)| {
            div()
                .id(("line", index))
                .role(Role::ListItem)
                .child(text!(id = "line", format!("! {line}")))
        }))
}
