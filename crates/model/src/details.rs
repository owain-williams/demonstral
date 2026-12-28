//! What an agent needs to know about a workflow besides its goal and steps.

use serde::{Deserialize, Serialize};

use crate::{
    Parameter,
    step::{rewrite_text, text},
};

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
    /// The named inputs, in the order the author gave them. Edit one with
    /// `Workflow::edit_parameter`, which notices what a new name leaves behind.
    pub parameters: Vec<Parameter>,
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
        for parameter in &mut self.parameters {
            parameter.tidy();
        }
    }

    /// Changes every text for which `rewrite` returns another.
    pub(crate) fn rewrite(&mut self, rewrite: &impl Fn(&str) -> Option<String>) {
        self.rewrite_statements(rewrite);
        for parameter in &mut self.parameters {
            parameter.rewrite(rewrite);
        }
    }

    /// Every text but those of the parameters.
    pub(crate) fn statements(&self) -> impl Iterator<Item = &String> {
        let lists = [
            &self.prerequisites,
            &self.assumptions,
            &self.permissions,
            &self.limitations,
            &self.verification,
            &self.questions,
        ];
        let single = [&self.trigger, &self.success_criterion];
        single
            .into_iter()
            .flatten()
            .chain(lists.into_iter().flatten())
    }

    /// Does the same as `rewrite`, but leaves the parameters as they are.
    pub(crate) fn rewrite_statements(&mut self, rewrite: &impl Fn(&str) -> Option<String>) {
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

    /// Does the same to an earlier version. A text in which `is_part` finds part of what is
    /// removed becomes that of the `later` version, or blank if it is not clear which one that is.
    pub(crate) fn rewrite_earlier(
        &mut self,
        rewrite: &impl Fn(&str) -> Option<String>,
        is_part: &impl Fn(&str) -> bool,
        later: &Self,
    ) {
        let mut later = later.clone();
        for (list, later) in self.lists().into_iter().zip(later.lists()) {
            let is_alike = list.len() == later.len();
            for (index, text) in list.iter_mut().enumerate() {
                let later = later.get(index).filter(|_| is_alike);
                rewrite_text(text, rewrite, is_part, later);
            }
        }
        for (text, later) in [
            (&mut self.trigger, &later.trigger),
            (&mut self.success_criterion, &later.success_criterion),
        ] {
            if let Some(text) = text {
                rewrite_text(text, rewrite, is_part, later.as_ref());
            }
        }
        let is_alike = self.parameters.len() == later.parameters.len();
        for (index, parameter) in self.parameters.iter_mut().enumerate() {
            let later = later.parameters.get(index).filter(|_| is_alike);
            parameter.rewrite_earlier(rewrite, is_part, later);
        }
        self.tidy();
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
