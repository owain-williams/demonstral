//! Workflow model: the canonical, editable representation of a demonstration's
//! goal, ordered steps, parameters and outcomes.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

mod annotation;
mod details;
mod history;
mod id;
mod parameter;
mod step;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use annotation::{AnnotationId, Annotations, Area, Mark, Spot};
pub use details::Details;
pub use history::{History, Kind};
pub use id::{AssetId, EventId, InvalidId, StepId};
pub use parameter::{
    Flaw, Parameter, ParameterProblem, ParameterType, Place, is_valid_name, literal, references,
};
pub use step::{ApprovalGate, Authored, BranchNote, Decision, Missing, Step};

/// What the user has authored about a demonstration. Kept apart from the recorded
/// events, so that editing a step never changes what was observed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workflow {
    pub goal: Option<String>,
    /// Changed only through `edit_details`, so that no edit escapes the final confirmation.
    #[serde(default)]
    details: Details,
    steps: Vec<Step>,
    /// Only of images that have some. Changed only through `annotate`, so that no change escapes
    /// review.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    annotations: BTreeMap<AssetId, Annotations>,
    /// Number of the most recently issued step ID, so that IDs are never reused.
    last_step: u32,
    /// Increases with every change to anything above, including decisions.
    #[serde(default)]
    revision: u32,
    /// The revision for which the user gave the final privacy confirmation. Any later change
    /// makes it out of date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    confirmed_revision: Option<u32>,
}

/// Something that must be done before a workflow may be exported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    Goal,
    /// Every step is reviewed or excluded.
    Decisions,
    /// The user said what to enter wherever text was entered, or excluded the step.
    TextEntries,
    /// Every parameter is complete, and every `{{name}}` refers to one.
    Parameters,
    /// At least one step is not excluded.
    IncludedStep,
    /// The final privacy confirmation, given for exactly what there is now.
    Confirmation,
}

impl Requirement {
    pub const ALL: [Self; 6] = [
        Self::Goal,
        Self::Decisions,
        Self::TextEntries,
        Self::Parameters,
        Self::IncludedStep,
        Self::Confirmation,
    ];
}

/// Why two steps cannot be combined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CannotCombine {
    /// The second does not directly follow the first.
    NotAdjacent,
    /// One was recorded and a person added the other. Together, what the person added would look
    /// as if it had been recorded.
    OnlyOneRecorded,
    /// The user still has to say what to enter in one of them. The text of the other would hide
    /// that.
    NeedsInput,
}

impl Workflow {
    pub fn new(goal: Option<String>) -> Self {
        Self {
            goal,
            ..Self::default()
        }
    }

    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    pub fn step(&self, id: StepId) -> Option<&Step> {
        self.steps.iter().find(|step| step.id == id)
    }

    /// The steps the user still has to mark as reviewed or excluded, in order.
    pub fn undecided(&self) -> impl Iterator<Item = &Step> {
        self.steps
            .iter()
            .filter(|step| step.decision() == Decision::NeedsReview)
    }

    /// The included steps for which the user still has to say what to enter, in order.
    pub fn needing_input(&self) -> impl Iterator<Item = &Step> {
        self.included().filter(|step| step.needs_input())
    }

    /// The steps that are not excluded, in order.
    pub fn included(&self) -> impl Iterator<Item = &Step> {
        self.steps
            .iter()
            .filter(|step| step.decision() != Decision::Excluded)
    }

    pub fn revision(&self) -> u32 {
        self.revision
    }

    /// Everything that stands in the way of an export.
    pub fn remaining(&self) -> Vec<Requirement> {
        let is_done = |requirement: &Requirement| match requirement {
            Requirement::Goal => self.goal.is_some(),
            Requirement::Decisions => self.undecided().next().is_none(),
            Requirement::TextEntries => self.needing_input().next().is_none(),
            Requirement::Parameters => self.parameter_problems().is_empty(),
            Requirement::IncludedStep => self.included().next().is_some(),
            Requirement::Confirmation => self.confirmed_revision == Some(self.revision),
        };
        let all = Requirement::ALL.into_iter();
        all.filter(|requirement| !is_done(requirement)).collect()
    }

    /// Gives or withdraws the final privacy confirmation. It is final, so it can be given only
    /// when nothing else remains. Returns whether anything changed.
    pub fn confirm(&mut self, is_confirmed: bool) -> bool {
        let is_possible = self.remaining() == [Requirement::Confirmation];
        let confirmed = match is_confirmed {
            true if is_possible => Some(self.revision),
            true => return false,
            false => None,
        };
        let has_changed = self.confirmed_revision != confirmed;
        self.confirmed_revision = confirmed;
        has_changed
    }

    /// Sets the goal. A blank one counts as none. Returns whether that changed anything.
    pub fn set_goal(&mut self, goal: &str) -> bool {
        let goal = step::text(goal);
        let changed = self.goal != goal;
        self.goal = goal;
        self.count(changed)
    }

    pub fn details(&self) -> &Details {
        &self.details
    }

    /// Changes what the user wrote about the workflow as a whole. Blank texts count as none.
    /// Returns whether that changed anything.
    pub fn edit_details(&mut self, edit: impl FnOnce(&mut Details)) -> bool {
        let mut details = self.details.clone();
        edit(&mut details);
        details.tidy();
        let changed = self.details != details;
        self.details = details;
        self.count(changed)
    }

    /// Changes one of the parameters. Its example has to be confirmed again if it changed.
    /// References keep an earlier name until `update_references`. Returns whether that changed
    /// anything.
    pub fn edit_parameter(&mut self, index: usize, edit: impl FnOnce(&mut Parameter)) -> bool {
        let parameters = &self.details.parameters;
        let Some(old) = parameters.get(index).cloned() else {
            return false;
        };
        // Also an invalid one, which has to be changed: a redaction can have left it.
        let is_ambiguous = matches!(
            self.name_flaw(index),
            Some(Flaw::NoName | Flaw::DuplicateName)
        );
        let is_own_name = !is_ambiguous && self.is_referred_to(&old.name);
        let former = old.former_name.clone();
        let former = former.filter(|name| self.is_referred_to(name));
        let former = former.or_else(|| is_own_name.then(|| old.name.clone()));
        self.edit_details(|details| {
            let new = &mut details.parameters[index];
            edit(new);
            new.tidy();
            new.is_example_safe &= new.example == old.example;
            new.former_name = former.filter(|name| *name != new.name);
        })
    }

    /// What is wrong with the name of a parameter.
    fn name_flaw(&self, index: usize) -> Option<Flaw> {
        let parameters = &self.details.parameters;
        let parameter = &parameters[index];
        let mut others = parameters.iter().enumerate();
        if parameter.name.is_empty() {
            Some(Flaw::NoName)
        } else if !parameter.has_valid_name() {
            Some(Flaw::InvalidName)
        } else if others.any(|(other, it)| other != index && it.is_called_like(parameter)) {
            Some(Flaw::DuplicateName)
        } else {
            None
        }
    }

    /// Everything that has to be put right about a parameter.
    pub fn flaws(&self, index: usize) -> Vec<Flaw> {
        let Some(parameter) = self.details.parameters.get(index) else {
            return Vec::new();
        };
        let has_no_options =
            parameter.kind == ParameterType::Choice && parameter.options.is_empty();
        let has_unconfirmed = !parameter.example.is_empty() && !parameter.is_example_safe;
        let others = [
            (parameter.description.is_empty(), Flaw::NoDescription),
            (has_no_options, Flaw::NoOptions),
            (has_unconfirmed, Flaw::UnconfirmedExample),
        ];
        let others = others.into_iter();
        let others = others.filter_map(|(is_there, flaw)| is_there.then_some(flaw));
        self.name_flaw(index).into_iter().chain(others).collect()
    }

    /// Everything about the parameters that prevents an export. What an excluded step refers to
    /// does not matter.
    pub fn parameter_problems(&self) -> Vec<ParameterProblem> {
        let parameters = &self.details.parameters;
        let mut problems = Vec::new();
        for (index, parameter) in parameters.iter().enumerate() {
            let flaws = self.flaws(index).into_iter();
            problems.extend(
                flaws.map(|flaw| ParameterProblem::Flawed(index, parameter.name.clone(), flaw)),
            );
        }
        let goal = self.goal.iter().map(|text| (Place::Goal, text));
        let details = self.details.statements();
        let details = details.map(|text| (Place::Details, text));
        let steps = self.included().flat_map(|step| {
            let texts = step.authored().texts().into_iter().flatten();
            texts.map(|text| (Place::Step(step.id), text))
        });
        for (place, text) in goal.chain(details).chain(steps) {
            for (_, name) in references(text) {
                let is_known = parameters.iter().any(|parameter| parameter.name == name);
                let problem = ParameterProblem::Unknown(place, name);
                if !is_known && !problems.contains(&problem) {
                    problems.push(problem);
                }
            }
        }
        problems
    }

    /// Whether anything refers to this name, also in an excluded step.
    fn is_referred_to(&self, name: &str) -> bool {
        let steps = self.steps.iter();
        let steps = steps.flat_map(|step| step.authored().texts().into_iter().flatten());
        let texts = self.goal.iter().chain(self.details.statements());
        let mut texts = texts.chain(steps);
        texts.any(|text| parameter::refers_to(text, name))
    }

    /// The earlier name of a parameter, if something still refers to that and no other parameter
    /// has it now.
    pub fn outdated_reference(&self, index: usize) -> Option<&str> {
        let parameters = &self.details.parameters;
        let former = parameters.get(index)?.former_name.as_deref()?;
        let is_taken = parameters.iter().any(|parameter| parameter.name == former);
        (!is_taken && self.is_referred_to(former)).then_some(former)
    }

    /// Makes everything that refers to the earlier name of a parameter refer to its current one.
    /// Reviewed steps this changes need review again. Returns whether there was anything to do.
    pub fn update_references(&mut self, index: usize) -> bool {
        let Some(old) = self.outdated_reference(index).map(str::to_owned) else {
            return false;
        };
        if self.name_flaw(index).is_some() {
            return false;
        }
        let new = self.details.parameters[index].name.clone();
        let rename = |text: &str| parameter::rename(text, &old, &new);
        self.goal = self.goal.take().map(|goal| rename(&goal).unwrap_or(goal));
        self.details.rewrite_statements(&rename);
        self.details.parameters[index].former_name = None;
        for step in &mut self.steps {
            step.rewrite(&rename);
        }
        self.count(true)
    }

    /// Whether a step can be linked to a parameter: it has a usable name, and the instruction does
    /// not refer to it yet.
    pub fn can_link(&self, id: StepId, index: usize) -> bool {
        let Some((step, parameter)) = self.step(id).zip(self.details.parameters.get(index)) else {
            return false;
        };
        let instruction = &step.authored().instruction;
        self.name_flaw(index).is_none() && !parameter::refers_to(instruction, &parameter.name)
    }

    /// Says in the instruction of a step to enter the value of a parameter, which answers what to
    /// enter in a text entry. Returns whether that was possible.
    pub fn link(&mut self, id: StepId, index: usize) -> bool {
        if !self.can_link(id, index) {
            return false;
        }
        let entry = format!("Enter {}.", self.details.parameters[index].reference());
        self.edit_step(id, |step| {
            step.instruction = step::join(&step.instruction, &entry);
        })
    }

    /// How many things the author left open. They do not prevent an export, but are counted in it.
    pub fn unresolved_items(&self) -> usize {
        self.details.questions.len()
    }

    /// Changes what the user wrote about a step. If that makes a difference, a reviewed step
    /// needs review again; an excluded one stays excluded. Returns whether it did.
    pub fn edit_step(&mut self, id: StepId, edit: impl FnOnce(&mut Authored)) -> bool {
        let changed = self.step_mut(id).is_some_and(|step| step.edit(edit));
        self.count(changed)
    }

    /// What is drawn on an image, if there is anything.
    pub fn annotations(&self, image: AssetId) -> Option<&Annotations> {
        self.annotations.get(&image)
    }

    /// Every image with annotations.
    pub fn annotated_images(&self) -> impl Iterator<Item = (AssetId, &Annotations)> {
        let all = self.annotations.iter();
        all.map(|(image, annotations)| (*image, annotations))
    }

    /// Changes what is drawn on an image. `events` are those that use it. If that makes a
    /// difference, every reviewed step with one of them needs review again; an excluded one stays
    /// excluded. Returns whether it did.
    pub fn annotate(
        &mut self,
        image: AssetId,
        events: &[EventId],
        edit: impl FnOnce(&mut Annotations),
    ) -> bool {
        let old = self.annotations(image).cloned().unwrap_or_default();
        let mut new = old.clone();
        edit(&mut new);
        new.tidy();
        let changed = new != old;
        if changed {
            if new.is_empty() {
                self.annotations.remove(&image);
            } else {
                self.annotations.insert(image, new);
            }
            self.reopen_reviewed(events);
        }
        self.count(changed)
    }

    fn reopen_reviewed(&mut self, events: &[EventId]) {
        for step in &mut self.steps {
            if step.decision() == Decision::Reviewed && step.has_any_of(events) {
                step.reopen();
            }
        }
    }

    /// Records the user's decision about a step. An incomplete step cannot be marked as
    /// reviewed; the error says what it lacks. Returns whether anything changed.
    pub fn decide(&mut self, id: StepId, decision: Decision) -> Result<bool, Vec<Missing>> {
        let changed = self
            .step_mut(id)
            .map_or(Ok(false), |step| step.decide(decision))?;
        Ok(self.count(changed))
    }

    /// Follows a redaction: changes every text for which `rewrite` returns another. The steps
    /// with a changed text or one of these changed events need review again, also excluded ones.
    /// The events have to include those of images whose annotations change.
    pub fn redact(&mut self, events: &[EventId], rewrite: impl Fn(&str) -> Option<String>) {
        if let Some(goal) = self.goal.as_deref().and_then(&rewrite) {
            self.set_goal(&goal);
        }
        self.edit_details(|details| details.rewrite(&rewrite));
        for step in &mut self.steps {
            if step.rewrite(&rewrite) || step.has_any_of(events) {
                step.reopen();
            }
        }
        for annotations in self.annotations.values_mut() {
            annotations.rewrite(&rewrite);
        }
        // Even if nothing here says so, what would be exported is no longer the same.
        self.count(true);
    }

    /// Moves the annotations of an image to the one that takes its place. That has the same size,
    /// so everything stays where it is. Does not count as a change by itself.
    pub fn replace_image(&mut self, old: AssetId, new: AssetId) {
        replace_key(&mut self.annotations, old, new);
    }

    /// Forgets the annotations of images that are not there any more, for which `is_there` returns
    /// false. Does not count as a change by itself.
    pub fn forget_images(&mut self, is_there: impl Fn(AssetId) -> bool) {
        self.annotations.retain(|image, _| is_there(*image));
    }

    /// Starts a new revision if something changed. Returns whether it did.
    fn count(&mut self, changed: bool) -> bool {
        self.revision += u32::from(changed);
        changed
    }

    fn step_mut(&mut self, id: StepId) -> Option<&mut Step> {
        self.steps.iter_mut().find(|step| step.id == id)
    }

    /// Whether a step was ever added, even if it is gone now.
    pub fn has_had_steps(&self) -> bool {
        self.last_step > 0
    }

    /// Appends a step and returns its ID.
    pub fn add_step(
        &mut self,
        instruction: impl Into<String>,
        source_events: Vec<EventId>,
    ) -> StepId {
        self.push_step(|id| Step::new(id, instruction.into(), source_events))
    }

    /// Appends a step where text was entered, for which the user has to write the instruction.
    /// Returns its ID.
    pub fn add_text_entry(&mut self, source_events: Vec<EventId>) -> StepId {
        self.push_step(|id| Step::text_entry(id, source_events))
    }

    fn push_step(&mut self, step: impl FnOnce(StepId) -> Step) -> StepId {
        let id = self.new_id();
        self.steps.push(step(id));
        self.count(true);
        id
    }

    fn new_id(&mut self) -> StepId {
        self.last_step += 1;
        StepId(self.last_step)
    }

    fn index_of(&self, id: StepId) -> Option<usize> {
        self.steps.iter().position(|step| step.id == id)
    }

    /// Adds an empty step for which nothing was recorded, and returns its ID.
    pub fn insert_step_after(&mut self, id: StepId) -> Option<StepId> {
        let index = self.index_of(id)?;
        let new = self.new_id();
        self.steps
            .insert(index + 1, Step::new(new, String::new(), Vec::new()));
        self.count(true);
        Some(new)
    }

    /// Whether `second` directly follows `first` and they can be made one step.
    pub fn can_combine(&self, first: StepId, second: StepId) -> Result<(), CannotCombine> {
        let pair = self.index_of(first).and_then(|index| {
            let next = self.steps.get(index + 1)?;
            (next.id == second).then_some((&self.steps[index], next))
        });
        let (first, second) = pair.ok_or(CannotCombine::NotAdjacent)?;
        if first.is_human_authored() != second.is_human_authored() {
            Err(CannotCombine::OnlyOneRecorded)
        } else if first.needs_input() || second.needs_input() {
            Err(CannotCombine::NeedsInput)
        } else {
            Ok(())
        }
    }

    /// Makes one step of two adjacent ones. It has the ID of the first, the events of both in the
    /// order they happened, and what was written about either. It needs review.
    pub fn combine(&mut self, first: StepId, second: StepId) -> Result<(), CannotCombine> {
        self.can_combine(first, second)?;
        let index = self.index_of(first).ok_or(CannotCombine::NotAdjacent)?;
        let next = self.steps.remove(index + 1);
        self.steps[index].absorb(next);
        self.count(true);
        Ok(())
    }

    /// Makes two steps of one. The second begins at one of its events, but not the first of them,
    /// and starts with this instruction, or with `None` if text was entered in it, so that the user has
    /// to say what to do there. Both get new IDs and need review.
    pub fn split(
        &mut self,
        id: StepId,
        at: EventId,
        instruction: Option<String>,
    ) -> Option<[StepId; 2]> {
        let index = self.index_of(id)?;
        let events = &self.steps[index].source_events;
        let at = events.iter().position(|event| *event == at)?;
        if at == 0 {
            return None;
        }
        let ids = [self.new_id(), self.new_id()];
        let step = self.steps.remove(index);
        self.steps
            .splice(index..index, step.split(at, ids, instruction));
        self.count(true);
        Some(ids)
    }

    /// Moves a step to another index. Changes nothing about when it was recorded. If it was
    /// reviewed, it needs review again; an excluded one stays excluded. Returns whether it moved.
    pub fn move_step(&mut self, id: StepId, to: usize) -> bool {
        let Some(from) = self.index_of(id) else {
            return false;
        };
        if from == to || to >= self.steps.len() {
            return false;
        }
        let mut step = self.steps.remove(from);
        if step.decision() == Decision::Reviewed {
            step.reopen();
        }
        self.steps.insert(to, step);
        self.count(true)
    }

    /// Removes a step and returns it. Its ID is never issued again.
    pub fn remove_step(&mut self, id: StepId) -> Option<Step> {
        let index = self.index_of(id)?;
        self.count(true);
        Some(self.steps.remove(index))
    }

    /// A step ID that is there twice or was never issued by this workflow. There is one only in
    /// a document that was damaged or changed outside Demonstral.
    pub fn conflicting_id(&self) -> Option<StepId> {
        let mut ids: Vec<_> = self.steps.iter().map(|step| step.id).collect();
        ids.sort();
        let twice = ids.windows(2).find(|pair| pair[0] == pair[1]);
        let unissued = || ids.iter().find(|id| !(1..=self.last_step).contains(&id.0));
        twice.map(|pair| &pair[0]).or_else(unissued).copied()
    }
}

fn replace_key(all: &mut BTreeMap<AssetId, Annotations>, old: AssetId, new: AssetId) {
    if let Some(annotations) = all.remove(&old) {
        all.insert(new, annotations);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workflow_survives_being_written_and_read() {
        let mut workflow = Workflow::new(Some("Book a slot".into()));
        workflow.add_step("Choose a duration", vec![EventId(1), EventId(2)]);
        assert_eq!(
            workflow.add_step("Check the price", vec![]).to_string(),
            "step-002"
        );

        let json = serde_json::to_string(&workflow).unwrap();
        assert_eq!(serde_json::from_str::<Workflow>(&json).unwrap(), workflow);
        assert_eq!(workflow.conflicting_id(), None);
    }

    #[test]
    fn the_id_of_a_removed_step_is_never_issued_again() {
        let mut workflow = Workflow::default();
        workflow.add_step("One", vec![]);
        let last = workflow.add_step("Two", vec![]);
        assert_eq!(workflow.remove_step(last).unwrap().id, last);
        assert_eq!(workflow.remove_step(last), None);

        let json = serde_json::to_string(&workflow).unwrap();
        let mut workflow: Workflow = serde_json::from_str(&json).unwrap();
        assert_eq!(workflow.add_step("Three", vec![]), StepId(3));
        assert_eq!(workflow.conflicting_id(), None);
    }

    #[test]
    fn duplicate_or_unissued_step_ids_are_inconsistent() {
        let mut workflow = Workflow::default();
        workflow.add_step("One", vec![]);
        let mut duplicated = workflow.clone();
        duplicated.steps.push(duplicated.steps[0].clone());
        assert_eq!(duplicated.conflicting_id(), Some(StepId(1)));

        workflow.steps[0].id = StepId(9);
        assert_eq!(workflow.conflicting_id(), Some(StepId(9)));
    }

    /// Ready to be confirmed, with one step reviewed and one excluded.
    fn decided() -> (Workflow, StepId) {
        let mut workflow = Workflow::new(Some("Book a slot".into()));
        let first = workflow.add_step("One", vec![EventId(1)]);
        let second = workflow.add_step("Two", vec![EventId(2)]);
        workflow.decide(first, Decision::Reviewed).unwrap();
        workflow.decide(second, Decision::Excluded).unwrap();
        (workflow, first)
    }

    #[test]
    fn everything_that_remains_is_named() {
        use Requirement as R;
        let mut workflow = Workflow::default();
        assert_eq!(
            workflow.remaining(),
            [R::Goal, R::IncludedStep, R::Confirmation]
        );
        let step = workflow.add_step("One", vec![]);
        assert_eq!(
            workflow.remaining(),
            [R::Goal, R::Decisions, R::Confirmation]
        );
        assert!(!workflow.confirm(true), "it comes last");
        workflow.set_goal("Book a slot");
        workflow.decide(step, Decision::Excluded).unwrap();
        assert_eq!(workflow.remaining(), [R::IncludedStep, R::Confirmation]);
        workflow.decide(step, Decision::Reviewed).unwrap();
        assert!(workflow.confirm(true));
        assert_eq!(workflow.remaining(), []);
        assert!(workflow.confirm(false));
        assert_eq!(workflow.remaining(), [R::Confirmation]);
    }

    #[test]
    fn any_change_invalidates_the_confirmation_and_is_a_new_revision() {
        let changes: [fn(&mut Workflow, StepId); 9] = [
            |workflow, _| assert!(workflow.set_goal("Other")),
            |workflow, _| {
                assert!(workflow.edit_details(|details| details.trigger = Some("Monday".into())));
            },
            |workflow, _| {
                assert!(workflow.edit_details(|details| details.questions.push("Who?".into())));
            },
            |workflow, id| assert!(workflow.edit_step(id, |step| step.title = Some("A".into()))),
            |workflow, id| assert!(workflow.decide(id, Decision::NeedsReview).unwrap()),
            |workflow, id| {
                workflow.decide(id, Decision::NeedsReview).unwrap();
                workflow.decide(id, Decision::Reviewed).unwrap();
            },
            // Such as a redacted name, which is not part of the workflow.
            |workflow, _| workflow.redact(&[], |_| None),
            |workflow, _| {
                workflow.add_step("Three", vec![]);
            },
            |workflow, id| drop(workflow.remove_step(id)),
        ];
        for change in changes {
            let (mut workflow, id) = decided();
            assert!(workflow.confirm(true));
            // Neither saving nor an edit without effect is a change.
            let json = serde_json::to_string(&workflow).unwrap();
            let mut workflow: Workflow = serde_json::from_str(&json).unwrap();
            assert!(!workflow.set_goal(" Book a slot "));
            assert!(!workflow.edit_details(|details| {
                details.trigger = Some(" ".into());
                details.questions.push(String::new());
            }));
            assert_eq!(workflow.remaining(), []);

            let revision = workflow.revision();
            change(&mut workflow, id);
            assert!(workflow.revision() > revision);
            assert!(workflow.remaining().contains(&Requirement::Confirmation));
        }
    }

    #[test]
    fn annotating_reopens_every_reviewed_step_with_the_image() {
        let mut workflow = Workflow::default();
        let ids: Vec<_> = (1..=4)
            .map(|n| workflow.add_step("Click", vec![EventId(n)]))
            .collect();
        for id in &ids {
            workflow.decide(*id, Decision::Reviewed).unwrap();
        }
        workflow.decide(ids[2], Decision::Excluded).unwrap();
        let image = AssetId(7);
        let events = [1, 2, 3].map(EventId);
        let label = |text: &str| Mark::Label {
            at: Spot { x: 3, y: 4 },
            text: text.into(),
        };
        assert!(workflow.annotate(image, &events, |all| all.marks.push(label(" Here "))));
        let decisions = |workflow: &Workflow| -> Vec<_> {
            workflow.steps().iter().map(Step::decision).collect()
        };
        use Decision::{Excluded, NeedsReview, Reviewed};
        assert_eq!(
            decisions(&workflow),
            [NeedsReview, NeedsReview, Excluded, Reviewed]
        );
        assert_eq!(workflow.annotations(image).unwrap().marks, [label("Here")]);

        let json = serde_json::to_string(&workflow).unwrap();
        assert_eq!(serde_json::from_str::<Workflow>(&json).unwrap(), workflow);
        // Neither of these is a change.
        workflow.decide(ids[0], Reviewed).unwrap();
        let revision = workflow.revision();
        assert!(!workflow.annotate(image, &events, |all| all.marks = vec![label("Here ")]));
        assert!(!workflow.annotate(AssetId(8), &events, |_| {}));
        assert_eq!(workflow.revision(), revision);
        assert_eq!(decisions(&workflow)[0], Reviewed);
        // Nothing is left of the last one.
        assert!(workflow.annotate(image, &events, |all| all.marks.clear()));
        assert_eq!(workflow.annotated_images().count(), 0);
    }

    #[test]
    fn a_workflow_saved_before_details_existed_has_none() {
        let json = r#"{"goal":"Book a slot","steps":[],"lastStep":0}"#;
        let workflow: Workflow = serde_json::from_str(json).unwrap();
        assert_eq!(*workflow.details(), Details::default());
        assert_eq!(workflow.unresolved_items(), 0);
        assert_eq!(workflow.annotated_images().count(), 0);
    }
}
