//! What an agent needs to know about a workflow besides its goal and steps.

use serde::{Deserialize, Serialize};

use crate::step::text;

/// Written by a person, and never filled in from what was recorded. Nothing here is required:
/// what is empty is unspecified.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Details {
    /// When or why to start the workflow, and in what situation.
    pub trigger: Option<String>,
    pub prerequisites: Vec<String>,
    /// Which apps and versions it was written for.
    pub assumptions: Vec<String>,
    /// What the agent or its account has to be allowed to do. States a need, and grants nothing.
    pub permissions: Vec<String>,
    pub limitations: Vec<String>,
    pub success_criterion: Option<String>,
    /// What a person checks at the end.
    pub verification: Vec<String>,
    pub questions: Vec<String>,
}

impl Details {
    /// Drops space around every text, and texts that are blank.
    pub(crate) fn tidy(&mut self) {
        for optional in [&mut self.trigger, &mut self.success_criterion] {
            *optional = optional.as_deref().and_then(text);
        }
        for list in self.lists() {
            *list = list.iter().filter_map(|item| text(item)).collect();
        }
    }

    /// Changes every text for which `rewrite` returns another.
    pub(crate) fn rewrite(&mut self, rewrite: &impl Fn(&str) -> Option<String>) {
        for text in self.lists().into_iter().flatten() {
            if let Some(new) = rewrite(text) {
                *text = new;
            }
        }
        for text in [&mut self.trigger, &mut self.success_criterion]
            .into_iter()
            .flatten()
        {
            if let Some(new) = rewrite(text) {
                *text = new;
            }
        }
    }

    fn lists(&mut self) -> [&mut Vec<String>; 6] {
        [
            &mut self.prerequisites,
            &mut self.assumptions,
            &mut self.permissions,
            &mut self.limitations,
            &mut self.verification,
            &mut self.questions,
        ]
    }
}
