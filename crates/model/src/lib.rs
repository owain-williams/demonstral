//! Workflow model: the canonical, editable representation of a demonstration's
//! goal, ordered steps, parameters and outcomes.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

mod id;
mod step;

use serde::{Deserialize, Serialize};

pub use id::{AssetId, EventId, InvalidId, StepId};
pub use step::{ApprovalGate, Authored, Decision, Missing, Step};

/// What the user has authored about a demonstration. Kept apart from the recorded
/// events, so that editing a step never changes what was observed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workflow {
    pub goal: Option<String>,
    steps: Vec<Step>,
    /// Number of the most recently issued step ID, so that IDs are never reused.
    last_step: u32,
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

    /// Sets the goal. A blank one counts as none. Returns whether that changed anything.
    pub fn set_goal(&mut self, goal: &str) -> bool {
        let goal = step::text(goal);
        let changed = self.goal != goal;
        self.goal = goal;
        changed
    }

    /// Changes what the user wrote about a step. If that makes a difference, a reviewed step
    /// needs review again; an excluded one stays excluded. Returns whether it did.
    pub fn edit_step(&mut self, id: StepId, edit: impl FnOnce(&mut Authored)) -> bool {
        self.step_mut(id).is_some_and(|step| step.edit(edit))
    }

    /// Records the user's decision about a step. An incomplete step cannot be marked as
    /// reviewed; the error says what it lacks. Returns whether anything changed.
    pub fn decide(&mut self, id: StepId, decision: Decision) -> Result<bool, Vec<Missing>> {
        self.step_mut(id)
            .map_or(Ok(false), |step| step.decide(decision))
    }

    /// Follows a redaction: changes every text for which `rewrite` returns another. The steps
    /// with a changed text or one of these changed events need review again, also excluded ones.
    pub fn redact(&mut self, events: &[EventId], rewrite: impl Fn(&str) -> Option<String>) {
        if let Some(goal) = self.goal.as_deref().and_then(&rewrite) {
            self.set_goal(&goal);
        }
        for step in &mut self.steps {
            let has_event = step
                .source_events
                .iter()
                .any(|event| events.contains(event));
            if step.rewrite(&rewrite) || has_event {
                step.reopen();
            }
        }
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
        self.last_step += 1;
        let id = StepId(self.last_step);
        self.steps
            .push(Step::new(id, instruction.into(), source_events));
        id
    }

    /// Removes a step and returns it. Its ID is never issued again.
    pub fn remove_step(&mut self, id: StepId) -> Option<Step> {
        let index = self.steps.iter().position(|step| step.id == id)?;
        Some(self.steps.remove(index))
    }

    /// Whether every step ID is unique and was issued by this workflow. False only for
    /// a document that was damaged or changed outside Demonstral.
    pub fn has_consistent_ids(&self) -> bool {
        let mut ids: Vec<_> = self.steps.iter().map(|step| step.id).collect();
        ids.sort();
        ids.windows(2).all(|pair| pair[0] != pair[1])
            && ids.iter().all(|id| (1..=self.last_step).contains(&id.0))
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
        assert!(workflow.has_consistent_ids());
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
        assert!(workflow.has_consistent_ids());
    }

    #[test]
    fn duplicate_or_unissued_step_ids_are_inconsistent() {
        let mut workflow = Workflow::default();
        workflow.add_step("One", vec![]);
        let mut duplicated = workflow.clone();
        duplicated.steps.push(duplicated.steps[0].clone());
        assert!(!duplicated.has_consistent_ids());

        workflow.steps[0].id = StepId(9);
        assert!(!workflow.has_consistent_ids());
    }
}
