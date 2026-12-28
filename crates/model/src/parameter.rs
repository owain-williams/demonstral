//! Named inputs: values that change each time the workflow is carried out. Everywhere else they
//! are written as `{{name}}`.

use std::{fmt, ops::Range};

use serde::{Deserialize, Serialize};

use crate::{
    StepId,
    step::{rewrite_text, text},
};

/// Written by a person. There is deliberately no type for a secret and no place for its value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Parameter {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ParameterType,
    pub is_required: bool,
    pub description: String,
    /// Used only by a choice, but kept while the type is another one.
    pub options: Vec<String>,
    /// Blank if there is none.
    pub example: String,
    /// The user said that exactly this example may be shared.
    pub is_example_safe: bool,
    /// The name that was in use before this one, as long as something still refers to it. Kept by
    /// `Workflow::edit_parameter`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub former_name: Option<String>,
}

impl Default for Parameter {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: ParameterType::default(),
            is_required: true,
            description: String::new(),
            options: Vec::new(),
            example: String::new(),
            is_example_safe: false,
            former_name: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ParameterType {
    #[default]
    Text,
    Number,
    Date,
    Time,
    Choice,
    YesNo,
}

impl ParameterType {
    pub const ALL: [Self; 6] = [
        Self::Text,
        Self::Number,
        Self::Date,
        Self::Time,
        Self::Choice,
        Self::YesNo,
    ];
}

/// Something about a parameter that has to be put right before an export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flaw {
    NoName,
    InvalidName,
    /// Names that differ only in upper and lower case count as the same.
    DuplicateName,
    NoDescription,
    NoOptions,
    UnconfirmedExample,
}

impl fmt::Display for Flaw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoName => "Write a name.",
            Self::InvalidName => "Use only letters, digits, spaces, - and _ in the name.",
            Self::DuplicateName => "Another input has this name. Change one of them.",
            Self::NoDescription => "Write a description.",
            Self::NoOptions => "Add at least one option.",
            Self::UnconfirmedExample => "Confirm that the example is safe to share, or clear it.",
        })
    }
}

/// Where something refers to a parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Goal,
    Details,
    Step(StepId),
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Goal => f.write_str("The goal"),
            Self::Details => f.write_str("A workflow detail"),
            Self::Step(id) => id.fmt(f),
        }
    }
}

/// Why the parameters prevent an export. The message can quote what the user wrote, so it is only
/// for the screen and never for a log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParameterProblem {
    /// Of the parameter at this index, which has this name.
    Flawed(usize, String, Flaw),
    /// No parameter has this name.
    Unknown(Place, String),
}

impl fmt::Display for ParameterProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Flawed(index, name, flaw) if name.is_empty() => {
                write!(f, "Input {}: {flaw}", index + 1)
            }
            Self::Flawed(index, name, flaw) => write!(f, "Input {} (“{name}”): {flaw}", index + 1),
            Self::Unknown(place, name) => {
                write!(
                    f,
                    "{place} refers to {{{{{name}}}}}, which is not an input. If it is only text, write \\{{{{{name}}}}}."
                )
            }
        }
    }
}

impl Parameter {
    pub fn has_valid_name(&self) -> bool {
        is_valid_name(&self.name)
    }

    /// How the rest of the workflow refers to it.
    pub fn reference(&self) -> String {
        reference(&self.name)
    }

    pub(crate) fn is_called_like(&self, other: &Self) -> bool {
        self.name.to_lowercase() == other.name.to_lowercase()
    }

    pub(crate) fn tidy(&mut self) {
        self.name = tidy_name(&self.name);
        for text in [&mut self.description, &mut self.example] {
            *text = text.trim().into();
        }
        let mut options = Vec::new();
        for option in self.options.iter().filter_map(|option| text(option)) {
            if !options.contains(&option) {
                options.push(option);
            }
        }
        self.options = options;
        self.is_example_safe &= !self.example.is_empty();
        self.former_name = self.former_name.take().filter(|name| !name.is_empty());
    }

    /// Changes every text. An example that is no longer the same has to be confirmed again.
    fn change_texts(&mut self, mut change: impl FnMut(&mut String)) {
        let example = self.example.clone();
        [&mut self.name, &mut self.description, &mut self.example]
            .into_iter()
            .chain(&mut self.options)
            .chain(&mut self.former_name)
            .for_each(&mut change);
        self.is_example_safe &= self.example == example;
    }

    pub(crate) fn rewrite(&mut self, rewrite: &impl Fn(&str) -> Option<String>) {
        self.change_texts(|text| {
            if let Some(new) = rewrite(text) {
                *text = new;
            }
        });
    }

    /// Does the same to an earlier version, as `Details::rewrite_earlier` does.
    pub(crate) fn rewrite_earlier(
        &mut self,
        rewrite: &impl Fn(&str) -> Option<String>,
        is_part: &impl Fn(&str) -> bool,
        later: Option<&Self>,
    ) {
        let has_same_options = later.is_some_and(|later| later.options.len() == self.options.len());
        let later: Vec<_> = later.map_or(Vec::new(), |later| {
            let options = later.options.iter().filter(|_| has_same_options);
            [&later.name, &later.description, &later.example]
                .into_iter()
                .chain(options)
                .collect()
        });
        let mut later = later.into_iter();
        self.change_texts(|text| rewrite_text(text, rewrite, is_part, later.next()));
    }
}

/// Such a name is safe to show as code: nothing in it can end that or become anything else.
pub fn is_valid_name(name: &str) -> bool {
    let is_allowed = |letter: char| letter.is_alphanumeric() || " -_".contains(letter);
    !name.is_empty() && name.chars().all(is_allowed)
}

/// White space inside a name counts as one space, because it cannot be told apart on screen.
fn tidy_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn reference(name: &str) -> String {
    format!("{{{{{name}}}}}")
}

/// Every `{{name}}` in a text: where it is, and the name, whether or not there is such a parameter.
/// After a backslash it is only text, as `literal` writes it.
pub fn references(text: &str) -> Vec<(Range<usize>, String)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(length) = text[from..].find("}}") {
        let end = from + length;
        // The innermost, if there are more braces than two.
        if let Some(start) = text[from..end].rfind("{{") {
            let start = from + start;
            if !text[..start].ends_with('\\') {
                found.push((start..end + 2, tidy_name(&text[start + 2..end])));
            }
        }
        from = end + 2;
    }
    found
}

/// A text in which nothing refers to a parameter, for one that was captured. Redaction finds the
/// original in it despite the backslashes.
pub fn literal(text: &str) -> String {
    let mut literal = String::new();
    let mut from = 0;
    for (at, _) in references(text) {
        literal.push_str(&text[from..at.start]);
        literal.push('\\');
        from = at.start;
    }
    literal + &text[from..]
}

pub(crate) fn refers_to(text: &str, name: &str) -> bool {
    references(text).iter().any(|(_, found)| found == name)
}

/// The text with every reference to `old` changed into one to `new`, or `None` without any.
pub(crate) fn rename(text: &str, old: &str, new: &str) -> Option<String> {
    let mut renamed = String::new();
    let mut from = 0;
    for (at, name) in references(text) {
        if name == old {
            renamed.push_str(&text[from..at.start]);
            renamed.push_str(&reference(new));
            from = at.end;
        }
    }
    (from > 0).then(|| renamed + &text[from..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Decision, EventId, History, Kind, Requirement, Workflow};

    fn named(name: &str) -> Parameter {
        Parameter {
            name: name.into(),
            description: "What it is".into(),
            ..Parameter::default()
        }
    }

    /// Two reviewed steps, and an excluded one that also uses the only parameter.
    fn workflow() -> (Workflow, [StepId; 3]) {
        let mut workflow = Workflow::new(Some("Book a slot".into()));
        workflow.edit_details(|details| details.parameters.push(named("date")));
        let steps = [
            ("Enter {{date}}", Decision::Reviewed),
            ("Press OK", Decision::Reviewed),
            ("Repeat {{ date }}", Decision::Excluded),
        ];
        let ids = steps.map(|(instruction, decision)| {
            let id = workflow.add_step(instruction, vec![]);
            workflow.decide(id, decision).unwrap();
            id
        });
        assert!(workflow.confirm(true));
        (workflow, ids)
    }

    fn instruction(workflow: &Workflow, id: StepId) -> &str {
        &workflow.step(id).unwrap().authored().instruction
    }

    fn problems(workflow: &Workflow) -> Vec<String> {
        let problems = workflow.parameter_problems();
        assert_eq!(
            problems.is_empty(),
            !workflow.remaining().contains(&Requirement::Parameters)
        );
        problems.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn references_are_found_and_renamed_in_place() {
        let names = |text| -> Vec<String> {
            let found = references(text).into_iter();
            found.map(|(_, name)| name).collect()
        };
        assert_eq!(
            names("{{a}} or {{ b  c }}, {{{d}}} é{{}}"),
            ["a", "b c", "d", ""]
        );
        assert_eq!(names("{{open {{x}} }} {y} {{z}"), ["x"]);
        assert_eq!(names("}} {{"), [""; 0]);
        let renamed = rename("é {{a}}{{b}} {{ a }}!", "a", "new one");
        assert_eq!(renamed.as_deref(), Some("é {{new one}}{{b}} {{new one}}!"));
        assert_eq!(rename("{{b}} a", "a", "c"), None);
    }

    #[test]
    fn every_flaw_blocks_the_export_and_names_the_input() {
        let (mut workflow, _) = workflow();
        workflow.edit_details(|details| {
            details.parameters.extend([
                Parameter::default(),
                named("Date"),
                named("a.b"),
                Parameter {
                    kind: ParameterType::Choice,
                    options: vec![" ".into()],
                    example: "Red".into(),
                    ..named("colour")
                },
            ]);
        });
        assert_eq!(
            problems(&workflow),
            [
                "Input 1 (“date”): Another input has this name. Change one of them.",
                "Input 2: Write a name.",
                "Input 2: Write a description.",
                "Input 3 (“Date”): Another input has this name. Change one of them.",
                "Input 4 (“a.b”): Use only letters, digits, spaces, - and _ in the name.",
                "Input 5 (“colour”): Add at least one option.",
                "Input 5 (“colour”): Confirm that the example is safe to share, or clear it.",
            ]
        );
        assert!(!workflow.confirm(true));
        workflow.edit_details(|details| drop(details.parameters.drain(1..4)));
        workflow.edit_parameter(1, |parameter| {
            parameter.options = ["Red", "Blue", "Red "].map(String::from).into();
            parameter.is_example_safe = true;
        });
        assert_eq!(problems(&workflow), [""; 0]);
        assert_eq!(workflow.details().parameters[1].options, ["Red", "Blue"]);
    }

    #[test]
    fn an_example_is_confirmed_exactly_as_it_is() {
        let (mut workflow, _) = workflow();
        let is_safe = |workflow: &Workflow| workflow.details().parameters[0].is_example_safe;
        workflow.edit_parameter(0, |parameter| parameter.is_example_safe = true);
        assert!(!is_safe(&workflow), "there is none");
        workflow.edit_parameter(0, |parameter| parameter.example = "1 May".into());
        workflow.edit_parameter(0, |parameter| parameter.is_example_safe = true);
        assert!(!workflow.edit_parameter(0, |parameter| parameter.example.push(' ')));
        assert!(is_safe(&workflow));
        workflow.edit_parameter(0, |parameter| parameter.example = "2 May".into());
        assert!(!is_safe(&workflow));
    }

    #[test]
    fn unknown_references_are_reported_wherever_they_would_be_exported() {
        let (mut workflow, ids) = workflow();
        workflow.set_goal("Book {{x}}");
        workflow.edit_details(|details| details.questions.push("{{y}}?".into()));
        workflow.edit_step(ids[1], |step| step.expected_outcome = Some("{{z}}".into()));
        workflow.edit_step(ids[2], |step| step.title = Some("{{left out}}".into()));
        assert_eq!(
            problems(&workflow),
            [
                "The goal refers to {{x}}, which is not an input. If it is only text, write \\{{x}}.",
                "A workflow detail refers to {{y}}, which is not an input. If it is only text, write \\{{y}}.",
                "step-002 refers to {{z}}, which is not an input. If it is only text, write \\{{z}}.",
            ]
        );
    }

    #[test]
    fn a_change_of_an_input_asks_for_the_confirmation_again_but_not_for_the_steps() {
        let changes: [fn(&mut Parameter); 3] = [
            |parameter| parameter.is_required = false,
            |parameter| parameter.kind = ParameterType::Date,
            |parameter| parameter.description = "Other".into(),
        ];
        for change in changes {
            let (mut workflow, _) = workflow();
            assert!(workflow.edit_parameter(0, change));
            assert_eq!(workflow.remaining(), [Requirement::Confirmation]);
        }
    }

    #[test]
    fn a_new_name_is_reported_until_the_references_follow() {
        let (mut workflow, ids) = workflow();
        let mut history = History::default();
        for name in ["d", "", "day", "day "] {
            history.change(&mut workflow, Kind::Typing("name"), None, |workflow| {
                workflow.edit_parameter(0, |parameter| parameter.name = name.into())
            });
        }
        let unknown = "step-001 refers to {{date}}, which is not an input. If it is only text, write \\{{date}}.";
        assert_eq!(problems(&workflow), [unknown]);
        assert_eq!(workflow.outdated_reference(0), Some("date"));
        history.change(&mut workflow, Kind::Edit, None, |workflow| {
            assert!(workflow.update_references(0));
        });
        assert_eq!(problems(&workflow), [""; 0]);
        assert_eq!(workflow.outdated_reference(0), None);
        assert_eq!(instruction(&workflow, ids[0]), "Enter {{day}}");
        assert_eq!(instruction(&workflow, ids[2]), "Repeat {{day}}");
        // Only what changed, and an excluded step stays excluded.
        let undecided: Vec<_> = workflow.undecided().map(|step| step.id).collect();
        assert_eq!(undecided, [ids[0]]);
        assert_eq!(workflow.included().count(), 2);

        history.undo(&mut workflow);
        assert_eq!(instruction(&workflow, ids[0]), "Enter {{date}}");
        assert_eq!(problems(&workflow), [unknown]);
        history.undo(&mut workflow);
        assert_eq!(problems(&workflow), [""; 0]);
    }

    #[test]
    fn braces_after_a_backslash_are_only_text() {
        for (text, expected) in [
            ("Click “{{a}}”, {{ b }}", r"Click “\{{a}}”, \{{ b }}"),
            ("{{{a}}} {{x {{b}} }}", r"{\{{a}}} {{x \{{b}} }}"),
            (r"\{{a}}", r"\{{a}}"),
            ("{a} }} {{", "{a} }} {{"),
        ] {
            assert_eq!(literal(text), expected);
            assert_eq!(references(expected), []);
        }
        assert_eq!(rename(r"\{{a}} {{a}}", "a", "b").unwrap(), r"\{{a}} {{b}}");
    }

    #[test]
    fn an_invalid_name_that_is_in_use_can_be_corrected_everywhere() {
        // As the user wrote it, and as a redaction leaves it.
        let (mut written, ids) = workflow();
        for name in ["a.b", "date"] {
            written.edit_parameter(0, |parameter| parameter.name = name.into());
        }
        written.edit_parameter(0, |parameter| parameter.name = "a.b".into());
        assert!(!written.update_references(0), "it is still invalid");
        written.edit_step(ids[0], |step| step.instruction = "Enter {{a.b}}".into());
        written.edit_step(ids[2], |step| step.instruction.clear());
        let (mut redacted, _) = workflow();
        redacted.redact(&[], |text| {
            text.contains("date")
                .then(|| text.replace("date", "[removed] date"))
        });
        for (mut workflow, old) in [(written, "a.b"), (redacted, "[removed] date")] {
            assert_eq!(
                instruction(&workflow, ids[0]),
                format!("Enter {{{{{old}}}}}")
            );
            for name in ["d.", "day"] {
                workflow.edit_parameter(0, |parameter| parameter.name = name.into());
                assert_eq!(workflow.outdated_reference(0), Some(old));
            }
            assert!(workflow.update_references(0));
            assert_eq!(instruction(&workflow, ids[0]), "Enter {{day}}");
            assert_eq!(problems(&workflow), [""; 0]);
        }
    }

    #[test]
    fn references_to_another_input_are_never_taken_over() {
        let (mut workflow, ids) = workflow();
        workflow.edit_details(|details| details.parameters.push(named("d")));
        for name in ["date", "dates"] {
            workflow.edit_parameter(1, |parameter| parameter.name = name.into());
        }
        assert_eq!(workflow.outdated_reference(1), None);
        assert!(!workflow.update_references(1));
        assert_eq!(instruction(&workflow, ids[0]), "Enter {{date}}");
    }

    #[test]
    fn removing_an_input_reports_what_still_refers_to_it() {
        let (mut workflow, _) = workflow();
        workflow.edit_details(|details| details.parameters.clear());
        assert_eq!(
            problems(&workflow),
            [
                "step-001 refers to {{date}}, which is not an input. If it is only text, write \\{{date}}."
            ]
        );
    }

    #[test]
    fn linking_answers_a_text_entry() {
        let (mut workflow, _) = workflow();
        let entry = workflow.add_text_entry(vec![EventId(1)]);
        assert!(!workflow.link(entry, 1), "there is no such input");
        assert!(workflow.link(entry, 0));
        assert_eq!(instruction(&workflow, entry), "Enter {{date}}.");
        assert_eq!(workflow.needing_input().count(), 0);
        assert!(!workflow.link(entry, 0), "it is linked already");
        workflow.decide(entry, Decision::Reviewed).unwrap();
        workflow.edit_details(|details| details.parameters.push(named("time")));
        assert!(workflow.link(entry, 1));
        let both = "Enter {{date}}. Enter {{time}}.";
        assert_eq!(instruction(&workflow, entry), both);
        assert_eq!(workflow.undecided().next().unwrap().id, entry);
    }

    #[test]
    fn redaction_reaches_every_text_of_an_input_also_in_the_past() {
        let (mut workflow, ids) = workflow();
        let mut history = History::default();
        for example in ["Zanzi", "Zanzibar", "Zanzib"] {
            history.change(&mut workflow, Kind::Edit, None, |workflow| {
                workflow.edit_parameter(0, |parameter| {
                    parameter.name = format!("{example} date");
                    parameter.description = format!("For {example}");
                    parameter.options = vec![example.into()];
                    parameter.example = example.into();
                });
                workflow.edit_step(ids[0], |step| {
                    step.instruction = format!("Enter {{{{{example} date}}}}");
                });
            });
        }
        history.change(&mut workflow, Kind::Edit, None, |workflow| {
            workflow.edit_parameter(0, |parameter| {
                parameter.name = "Zanzibar date".into();
                parameter.description = "For Zanzibar".into();
                parameter.options = vec!["Zanzibar".into()];
                parameter.example = "Zanzibar".into();
            });
            workflow.edit_parameter(0, |parameter| parameter.is_example_safe = true);
            workflow.edit_step(ids[0], |step| {
                step.instruction = "Enter {{Zanzibar date}}".into();
            });
        });
        let rewrite = |text: &str| {
            text.contains("Zanzibar")
                .then(|| text.replace("Zanzibar", "X"))
        };
        workflow.redact(&[], rewrite);
        history.redact(&workflow, &[], rewrite, |text| text.contains("Zanz"));
        assert!(!format!("{workflow:?} {history:?}").contains("Zanz"));
        let parameter = &workflow.details().parameters[0];
        assert_eq!((&*parameter.name, &*parameter.example), ("X date", "X"));
        assert!(!parameter.is_example_safe, "it is another one now");
        assert_eq!(instruction(&workflow, ids[0]), "Enter {{X date}}");
    }

    #[test]
    fn a_parameter_survives_being_written_and_read() {
        let (mut workflow, _) = workflow();
        for (index, kind) in ParameterType::ALL.into_iter().enumerate() {
            workflow.edit_details(|details| {
                details.parameters.push(Parameter {
                    kind,
                    former_name: Some("old".into()),
                    ..named(&format!("input {index}"))
                });
            });
        }
        let json = serde_json::to_string(&workflow).unwrap();
        assert_eq!(serde_json::from_str::<Workflow>(&json).unwrap(), workflow);
    }
}
