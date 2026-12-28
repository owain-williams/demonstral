//! Workflow model: the canonical, editable representation of a demonstration's
//! goal, ordered steps, parameters and outcomes.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

mod id;

use serde::{Deserialize, Serialize};

pub use id::{AssetId, EventId, InvalidId, StepId};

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: StepId,
    pub instruction: String,
    /// The recorded events this step describes. Empty for a step the user added.
    pub source_events: Vec<EventId>,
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
        self.steps.push(Step {
            id,
            instruction: instruction.into(),
            source_events,
        });
        id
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
