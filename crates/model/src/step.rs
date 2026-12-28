//! A step: what the user wrote about it, and what they decided.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{EventId, StepId};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: StepId,
    /// Changed only through `Workflow::edit_step`, so that no edit escapes review.
    #[serde(flatten)]
    authored: Authored,
    /// The recorded events this step describes. Empty for a step the user added.
    pub source_events: Vec<EventId>,
    #[serde(default)]
    decision: Decision,
    /// Something was entered here that was deliberately not recorded. Only the user can say what
    /// to do, so there is no instruction until they write one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_text_entry: bool,
}

/// What the user can write about a step. Only the first instruction is made from what was
/// recorded; nothing else here was observed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Authored {
    #[serde(default)]
    pub title: Option<String>,
    pub instruction: String,
    #[serde(default)]
    pub rationale: Option<String>,
    /// What should happen. Human-authored, and never evidence that it did.
    #[serde(default)]
    pub expected_outcome: Option<String>,
    /// What did happen, as confirmed by a person.
    #[serde(default)]
    pub observed_outcome: Option<String>,
    #[serde(default)]
    pub approval_gate: Option<ApprovalGate>,
    /// What else can happen. Human-authored, and never observed.
    #[serde(default)]
    pub branch_notes: Vec<BranchNote>,
}

/// What to do or expect if something other than the recorded course happens.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchNote {
    pub condition: String,
    pub outcome: String,
}

/// A point at which an agent must stop until a person approves.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalGate {
    pub name: String,
    pub instruction: String,
}

/// Whether a step may be handed off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    #[default]
    NeedsReview,
    Reviewed,
    Excluded,
}

/// Something a step must have before it can be marked as reviewed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    Instruction,
    /// The instruction of a step where text was entered.
    TextEntry,
    GateName,
    GateInstruction,
    BranchCondition,
    BranchOutcome,
}

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Instruction => "Write an instruction.",
            Self::TextEntry => "Say what to enter here, or exclude the step.",
            Self::GateName => "Name the approval gate.",
            Self::GateInstruction => "Say what the approval gate asks for.",
            Self::BranchCondition => "Say when each branch note applies.",
            Self::BranchOutcome => "Say what to do or expect in each branch note.",
        })
    }
}

impl Step {
    pub(crate) fn new(id: StepId, instruction: String, source_events: Vec<EventId>) -> Self {
        Self {
            id,
            authored: Authored {
                instruction,
                ..Authored::default()
            },
            source_events,
            decision: Decision::default(),
            is_text_entry: false,
        }
    }

    pub(crate) fn text_entry(id: StepId, source_events: Vec<EventId>) -> Self {
        Self {
            is_text_entry: true,
            ..Self::new(id, String::new(), source_events)
        }
    }

    pub fn authored(&self) -> &Authored {
        &self.authored
    }

    pub fn decision(&self) -> Decision {
        self.decision
    }

    /// Whether a person added it, so that nothing was ever recorded for it.
    pub fn is_human_authored(&self) -> bool {
        self.source_events.is_empty()
    }

    /// Whether it says the same about the same events, whatever was decided about it.
    pub(crate) fn has_content_of(&self, other: &Self) -> bool {
        self.authored == other.authored && self.source_events == other.source_events
    }

    pub(crate) fn has_any_of(&self, events: &[EventId]) -> bool {
        self.source_events
            .iter()
            .any(|event| events.contains(event))
    }

    pub(crate) fn with_decision(mut self, decision: Decision) -> Self {
        self.decision = decision;
        self
    }

    /// Makes this and the step after it one, which needs review.
    pub(crate) fn absorb(&mut self, next: Self) {
        self.authored = std::mem::take(&mut self.authored).and_then(next.authored);
        // Otherwise part of the instruction can still be what was recorded.
        self.is_text_entry &= next.is_text_entry;
        self.source_events.extend(next.source_events);
        // The authored order of the two says nothing about when their events happened.
        self.source_events.sort();
        self.source_events.dedup();
        self.reopen();
    }

    /// Makes two steps of it, both of which need review. The second begins at the event with this
    /// index. What is to be done, what else can happen, and a gate before it, stay with the first,
    /// and what comes out of it goes to the second. Without an instruction, text was entered in the
    /// second.
    pub(crate) fn split(
        self,
        at: usize,
        [first, second]: [StepId; 2],
        instruction: Option<String>,
    ) -> [Self; 2] {
        let mut events = self.source_events;
        let later = events.split_off(at);
        let mut authored = self.authored;
        let mut end = match instruction {
            Some(instruction) => Self::new(second, instruction, later),
            None => Self::text_entry(second, later),
        };
        end.authored.expected_outcome = authored.expected_outcome.take();
        end.authored.observed_outcome = authored.observed_outcome.take();
        let mut start = Self::new(first, String::new(), events);
        start.authored = authored;
        start.is_text_entry = self.is_text_entry;
        [start, end]
    }

    /// Whether text was entered here. All of its instruction then comes from a person.
    pub fn is_text_entry(&self) -> bool {
        self.is_text_entry
    }

    /// Whether the user still has to say what to enter here. No decision changes that.
    pub fn needs_input(&self) -> bool {
        self.is_text_entry && self.authored.instruction.is_empty()
    }

    /// What to call the step where there is room for one line. Empty if nobody wrote anything.
    pub fn heading(&self) -> &str {
        let authored = &self.authored;
        authored.title.as_deref().unwrap_or(&authored.instruction)
    }

    /// Everything that stands in the way of marking it as reviewed.
    pub fn missing(&self) -> Vec<Missing> {
        let gate = self.authored.approval_gate.as_ref();
        let notes = &self.authored.branch_notes;
        [
            (
                self.authored.instruction.is_empty(),
                if self.is_text_entry {
                    Missing::TextEntry
                } else {
                    Missing::Instruction
                },
            ),
            (
                gate.is_some_and(|gate| gate.name.is_empty()),
                Missing::GateName,
            ),
            (
                gate.is_some_and(|gate| gate.instruction.is_empty()),
                Missing::GateInstruction,
            ),
            (
                notes.iter().any(|note| note.condition.is_empty()),
                Missing::BranchCondition,
            ),
            (
                notes.iter().any(|note| note.outcome.is_empty()),
                Missing::BranchOutcome,
            ),
        ]
        .into_iter()
        .filter_map(|(is_missing, what)| is_missing.then_some(what))
        .collect()
    }

    pub(crate) fn edit(&mut self, edit: impl FnOnce(&mut Authored)) -> bool {
        let mut authored = self.authored.clone();
        edit(&mut authored);
        authored.tidy();
        if authored == self.authored {
            return false;
        }
        self.authored = authored;
        if self.decision == Decision::Reviewed {
            self.decision = Decision::NeedsReview;
        }
        true
    }

    /// Changes every text the user wrote about it for which `rewrite` returns another. Returns
    /// whether there was one.
    pub(crate) fn rewrite(&mut self, rewrite: &impl Fn(&str) -> Option<String>) -> bool {
        self.edit(|authored| {
            for text in authored.texts_mut().into_iter().flatten() {
                if let Some(new) = rewrite(text) {
                    *text = new;
                }
            }
        })
    }

    /// Does the same to an earlier version. A text in which `is_part` finds part of what is
    /// removed, such as one saved while it was being typed, becomes that of the `later` version.
    pub(crate) fn rewrite_earlier(
        &mut self,
        rewrite: &impl Fn(&str) -> Option<String>,
        is_part: &impl Fn(&str) -> bool,
        later: Option<&Self>,
    ) -> bool {
        let later = later.map(|step| step.authored.clone()).unwrap_or_default();
        self.edit(|authored| {
            let later_texts = later.texts();
            // Otherwise it is not clear which note is which.
            let has_same_notes = authored.branch_notes.len() == later.branch_notes.len();
            let notes_from = later_texts.len() - 2 * later.branch_notes.len();
            for (index, text) in authored.texts_mut().into_iter().enumerate() {
                let Some(text) = text else {
                    continue;
                };
                let later = later_texts.get(index).copied().flatten();
                let later = later.filter(|_| has_same_notes || index < notes_from);
                rewrite_text(text, rewrite, is_part, later);
            }
        })
    }

    pub(crate) fn reopen(&mut self) {
        self.decision = Decision::NeedsReview;
    }

    pub(crate) fn decide(&mut self, decision: Decision) -> Result<bool, Vec<Missing>> {
        if decision == Decision::Reviewed {
            let missing = self.missing();
            if !missing.is_empty() {
                return Err(missing);
            }
        }
        let changed = self.decision != decision;
        self.decision = decision;
        Ok(changed)
    }
}

impl Authored {
    /// Every text. All but those of the branch notes, which come last, are always at the same place.
    pub(crate) fn texts(&self) -> Vec<Option<&String>> {
        let gate = self.approval_gate.as_ref();
        let notes = self.branch_notes.iter();
        let notes = notes.flat_map(|note| [&note.condition, &note.outcome]);
        let texts = [
            self.title.as_ref(),
            Some(&self.instruction),
            self.rationale.as_ref(),
            self.expected_outcome.as_ref(),
            self.observed_outcome.as_ref(),
            gate.map(|gate| &gate.name),
            gate.map(|gate| &gate.instruction),
        ];
        texts.into_iter().chain(notes.map(Some)).collect()
    }

    /// The same, in the same order.
    fn texts_mut(&mut self) -> Vec<Option<&mut String>> {
        let (name, instruction) = self
            .approval_gate
            .as_mut()
            .map(|gate| (&mut gate.name, &mut gate.instruction))
            .unzip();
        let notes = self.branch_notes.iter_mut();
        let notes = notes.flat_map(|note| [&mut note.condition, &mut note.outcome]);
        let texts = [
            self.title.as_mut(),
            Some(&mut self.instruction),
            self.rationale.as_mut(),
            self.expected_outcome.as_mut(),
            self.observed_outcome.as_mut(),
            name,
            instruction,
        ];
        texts.into_iter().chain(notes.map(Some)).collect()
    }

    /// Everything both say, in this order. No approval gate is lost: one from either is a gate
    /// before both.
    fn and_then(self, next: Self) -> Self {
        let either = |first: Option<String>, second: Option<String>| match (first, second) {
            (Some(first), Some(second)) if first != second => Some(join(&first, &second)),
            (first, second) => first.or(second),
        };
        let both =
            |first: String, second: String| either(text(&first), text(&second)).unwrap_or_default();
        let mut branch_notes = self.branch_notes;
        for note in next.branch_notes {
            if !branch_notes.contains(&note) {
                branch_notes.push(note);
            }
        }
        Self {
            title: either(self.title, next.title),
            // Also if they are the same: then it was done twice.
            instruction: join(&self.instruction, &next.instruction),
            rationale: either(self.rationale, next.rationale),
            expected_outcome: either(self.expected_outcome, next.expected_outcome),
            observed_outcome: either(self.observed_outcome, next.observed_outcome),
            approval_gate: match (self.approval_gate, next.approval_gate) {
                (Some(first), Some(second)) => Some(ApprovalGate {
                    name: both(first.name, second.name),
                    instruction: both(first.instruction, second.instruction),
                }),
                (first, second) => first.or(second),
            },
            branch_notes,
        }
    }

    /// Drops space around every text. A blank optional text counts as none, and so does a branch
    /// note without any text.
    fn tidy(&mut self) {
        for optional in [
            &mut self.title,
            &mut self.rationale,
            &mut self.expected_outcome,
            &mut self.observed_outcome,
        ] {
            *optional = optional.as_deref().and_then(text);
        }
        self.instruction = self.instruction.trim().into();
        if let Some(gate) = &mut self.approval_gate {
            gate.name = gate.name.trim().into();
            gate.instruction = gate.instruction.trim().into();
        }
        for note in &mut self.branch_notes {
            note.condition = note.condition.trim().into();
            note.outcome = note.outcome.trim().into();
        }
        self.branch_notes
            .retain(|note| !note.condition.is_empty() || !note.outcome.is_empty());
    }
}

/// Changes a text of an earlier version if `rewrite` returns another. One in which `is_part` finds
/// part of what is removed becomes the `later` one, or blank without one.
pub(crate) fn rewrite_text(
    text: &mut String,
    rewrite: &impl Fn(&str) -> Option<String>,
    is_part: &impl Fn(&str) -> bool,
    later: Option<&String>,
) {
    if let Some(new) = rewrite(text) {
        *text = new;
    } else if is_part(text) {
        *text = later.cloned().unwrap_or_default();
    }
}

/// Two texts as sentences after each other.
pub(crate) fn join(first: &str, second: &str) -> String {
    if first.is_empty() || second.is_empty() {
        return format!("{first}{second}");
    }
    let is_ended = first.ends_with(['.', '!', '?', ':', ';', '…', '。']);
    format!("{first}{} {second}", if is_ended { "" } else { "." })
}

pub(crate) fn text(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Details, Requirement, Workflow};

    fn workflow() -> (Workflow, StepId) {
        let mut workflow = Workflow::default();
        let id = workflow.add_step("Click Approve", vec![EventId(1)]);
        (workflow, id)
    }

    #[test]
    fn any_real_edit_of_a_reviewed_step_needs_review_again() {
        let edits: [fn(&mut Authored); 7] = [
            |step| step.title = Some("Approve".into()),
            |step| step.instruction = "Press Approve".into(),
            |step| step.rationale = Some("It is due".into()),
            |step| step.expected_outcome = Some("It is approved".into()),
            |step| step.observed_outcome = Some("It was approved".into()),
            |step| step.approval_gate = Some(ApprovalGate::default()),
            |step| {
                step.branch_notes.push(BranchNote {
                    condition: "It is late".into(),
                    outcome: "Wait".into(),
                });
            },
        ];
        for edit in edits {
            let (mut workflow, id) = workflow();
            assert_eq!(workflow.undecided().count(), 1);
            assert_eq!(workflow.decide(id, Decision::Reviewed), Ok(true));
            assert_eq!(workflow.undecided().count(), 0);
            // Neither of these changes what was reviewed.
            assert!(!workflow.edit_step(id, |step| step.instruction.push(' ')));
            assert!(!workflow.edit_step(id, |step| step.title = Some("  ".into())));
            assert!(!workflow.edit_step(id, |step| {
                step.branch_notes.push(BranchNote::default());
            }));
            assert_eq!(workflow.step(id).unwrap().decision(), Decision::Reviewed);

            assert!(workflow.edit_step(id, edit));
            let step = workflow.step(id).unwrap();
            assert_eq!(step.decision(), Decision::NeedsReview);
            assert_eq!(step.source_events, [EventId(1)]);
        }
    }

    #[test]
    fn an_excluded_step_is_included_only_on_request() {
        let (mut workflow, id) = workflow();
        workflow.decide(id, Decision::Excluded).unwrap();
        assert!(workflow.edit_step(id, |step| step.title = Some("Approve".into())));
        assert_eq!(workflow.step(id).unwrap().decision(), Decision::Excluded);
        workflow.decide(id, Decision::NeedsReview).unwrap();
        assert_eq!(workflow.undecided().next().unwrap().id, id);
    }

    #[test]
    fn redacting_reaches_every_text_and_reopens_every_affected_step() {
        let (mut workflow, first) = workflow();
        let by_event = workflow.add_step("Unrelated", vec![EventId(2)]);
        let excluded = workflow.add_step("Type secret", vec![]);
        let other = workflow.add_step("Unrelated", vec![EventId(3)]);
        workflow.set_goal("Find secret");
        workflow.edit_details(|details| {
            let list = || vec![String::from("a secret b")];
            *details = Details {
                trigger: list().pop(),
                prerequisites: list(),
                assumptions: list(),
                permissions: list(),
                limitations: list(),
                success_criterion: list().pop(),
                verification: list(),
                questions: list(),
                parameters: Vec::new(),
            };
        });
        workflow.edit_step(first, |step| {
            let text = || Some(String::from("a secret b"));
            *step = Authored {
                title: text(),
                instruction: "a secret b".into(),
                rationale: text(),
                expected_outcome: text(),
                observed_outcome: text(),
                approval_gate: Some(ApprovalGate {
                    name: "secret".into(),
                    instruction: "secret".into(),
                }),
                branch_notes: vec![BranchNote {
                    condition: "secret".into(),
                    outcome: "secret".into(),
                }],
            };
        });
        for id in [first, by_event, other] {
            workflow.decide(id, Decision::Reviewed).unwrap();
        }
        workflow.decide(excluded, Decision::Excluded).unwrap();

        workflow.redact(&[EventId(2)], |text| {
            text.contains("secret").then(|| text.replace("secret", "X"))
        });
        assert!(!serde_json::to_string(&workflow).unwrap().contains("secret"));
        assert_eq!(workflow.goal.as_deref(), Some("Find X"));
        assert_eq!(workflow.details().questions, ["a X b"]);
        let gate = workflow
            .step(first)
            .unwrap()
            .authored()
            .approval_gate
            .clone();
        assert_eq!(gate.unwrap().name, "X");
        // An excluded step as well: what was decided about it is no longer what it says.
        let undecided: Vec<_> = workflow.undecided().map(|step| step.id).collect();
        assert_eq!(undecided, [first, by_event, excluded]);
        assert_eq!(workflow.step(other).unwrap().decision(), Decision::Reviewed);
    }

    #[test]
    fn an_incomplete_step_cannot_be_reviewed() {
        let (mut workflow, id) = workflow();
        workflow.edit_step(id, |step| {
            step.instruction = " ".into();
            step.approval_gate = Some(ApprovalGate::default());
            for (condition, outcome) in [("It is late", ""), ("", "Wait")] {
                step.branch_notes.push(BranchNote {
                    condition: condition.into(),
                    outcome: outcome.into(),
                });
            }
        });
        assert_eq!(
            workflow.decide(id, Decision::Reviewed),
            Err(vec![
                Missing::Instruction,
                Missing::GateName,
                Missing::GateInstruction,
                Missing::BranchCondition,
                Missing::BranchOutcome
            ])
        );
        assert_eq!(workflow.step(id).unwrap().decision(), Decision::NeedsReview);
        assert_eq!(workflow.decide(id, Decision::Excluded), Ok(true));
    }

    #[test]
    fn a_text_entry_needs_an_instruction_whatever_is_decided() {
        let mut workflow = Workflow::new(Some("Book a slot".into()));
        workflow.add_step("Click Approve", vec![EventId(1)]);
        let id = workflow.add_text_entry(vec![EventId(2)]);
        let needs_input = |workflow: &Workflow| {
            let is_named = workflow.needing_input().map(|step| step.id).eq([id]);
            let is_required = workflow.remaining().contains(&Requirement::TextEntries);
            assert_eq!(is_named, is_required);
            is_named
        };
        assert!(needs_input(&workflow));
        let refused = Err(vec![Missing::TextEntry]);
        assert_eq!(workflow.decide(id, Decision::Reviewed), refused);
        // A title does not say what to enter.
        workflow.edit_step(id, |step| step.title = Some("Date".into()));
        workflow.edit_step(id, |step| step.instruction = "  ".into());
        assert!(needs_input(&workflow));

        // Not even a document in which it was marked as reviewed gets around it.
        let json = serde_json::to_string(&workflow).unwrap();
        let json = json.replace("needsReview", "reviewed");
        let mut reviewed: Workflow = serde_json::from_str(&json).unwrap();
        assert_eq!(reviewed.undecided().count(), 0);
        assert!(needs_input(&reviewed));
        assert!(!reviewed.confirm(true));

        workflow.decide(id, Decision::Excluded).unwrap();
        assert!(!needs_input(&workflow));
        workflow.decide(id, Decision::NeedsReview).unwrap();
        assert!(needs_input(&workflow));
        workflow.edit_step(id, |step| step.instruction = "Enter the date".into());
        assert!(!needs_input(&workflow));
        assert_eq!(workflow.decide(id, Decision::Reviewed), Ok(true));
        // Taking it back leaves the question open again.
        workflow.edit_step(id, |step| step.instruction.clear());
        assert!(needs_input(&workflow));
    }

    #[test]
    fn steps_saved_before_reviews_existed_need_review() {
        let json = r#"{"id":"step-001","instruction":"Click","sourceEvents":["event-001"]}"#;
        let step: Step = serde_json::from_str(json).unwrap();
        assert_eq!(step, Step::new(StepId(1), "Click".into(), vec![EventId(1)]));
    }
}
