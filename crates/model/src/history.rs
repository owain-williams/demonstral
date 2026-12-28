//! Undo and redo for one editing session. Only in memory: closing a demonstration forgets it.
//!
//! What was deleted or redacted is taken out of every earlier version too, and what was undone
//! before that is forgotten, so that neither undo nor redo can bring it back.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use crate::{
    AnnotationId, Annotations, AssetId, Decision, Details, EventId, Step, StepId, Workflow,
    replace_key,
};

/// What kind of change it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Typing in the text with this name. Uninterrupted typing in one text is one change.
    Typing(&'static str),
    Edit,
    /// Excluding a step, or including it again.
    Exclusion,
    Combine,
    Split,
    Move,
    Add,
    /// Adding or removing an annotation, or moving it with the pointer.
    Annotation,
    /// Typing in an annotation, or moving it with the keyboard. Doing so to one of them without
    /// interruption is one change.
    Adjusting(AssetId, AnnotationId),
}

impl Kind {
    fn is_continuous(self) -> bool {
        matches!(self, Self::Typing(_) | Self::Adjusting(..))
    }
}

/// Every change since the demonstration was opened, without a limit.
#[derive(Debug, Default)]
pub struct History {
    /// The oldest first.
    changes: Vec<Change>,
    /// What was undone since the last change, the most recent last. `before` is what redoing it
    /// brings back.
    undone: Vec<Change>,
    /// Whether more typing in the same text still belongs to the last change.
    is_typing: bool,
}

#[derive(Debug)]
struct Change {
    kind: Kind,
    /// The step it is about. `None` for the goal and the details.
    step: Option<StepId>,
    /// The steps between which it moved content: the ones that were combined, or the one that was
    /// split and what became of it.
    mixed: Vec<StepId>,
    /// The events of the image it is about, if it changed annotations.
    events: Vec<EventId>,
    before: Version,
}

/// Versions share the details, the steps and the annotations in which they do not differ.
#[derive(Clone, Debug)]
struct Version {
    goal: Option<String>,
    details: Arc<Details>,
    steps: Vec<Arc<Step>>,
    annotations: Arc<BTreeMap<AssetId, Annotations>>,
}

impl Version {
    fn step(&self, id: StepId) -> Option<&Arc<Step>> {
        self.steps.iter().find(|step| step.id == id)
    }

    /// Whether going back from `later` to this would make a difference.
    fn is_same(&self, later: &Self, change: &Change) -> bool {
        let decision = |version: &Self| {
            let step = change.step.filter(|_| change.kind == Kind::Exclusion)?;
            Some(version.step(step)?.decision())
        };
        self.goal == later.goal
            && self.details == later.details
            && self.annotations == later.annotations
            && self.steps.len() == later.steps.len()
            && self
                .steps
                .iter()
                .zip(&later.steps)
                .all(|(a, b)| Arc::ptr_eq(a, b) || a.id == b.id && a.has_content_of(b))
            && decision(self) == decision(later)
    }
}

impl History {
    /// What `undo` would reverse.
    pub fn last(&self) -> Option<Kind> {
        self.changes.last().map(|change| change.kind)
    }

    /// What `redo` would bring back.
    pub fn last_undone(&self) -> Option<Kind> {
        self.undone.last().map(|change| change.kind)
    }

    /// Makes later typing a change of its own.
    pub fn end_typing(&mut self) {
        self.is_typing = false;
    }

    /// Makes a change and remembers what was there before, if it changed anything. Give combining
    /// and splitting to the methods below.
    pub fn change<T>(
        &mut self,
        workflow: &mut Workflow,
        kind: Kind,
        step: Option<StepId>,
        change: impl FnOnce(&mut Workflow) -> T,
    ) -> T {
        let is_continued = self.is_typing
            && kind.is_continuous()
            && self
                .changes
                .last()
                .is_some_and(|last| (last.kind, last.step) == (kind, step));
        if is_continued {
            return change(workflow);
        }
        let before = self.version(workflow);
        let revision = workflow.revision;
        let result = change(workflow);
        if workflow.revision != revision {
            self.changes.push(Change {
                kind,
                step,
                mixed: Vec::new(),
                events: Vec::new(),
                before,
            });
            self.undone.clear();
            self.is_typing = kind.is_continuous();
        }
        result
    }

    /// Combines two adjacent steps. Returns whether that was possible.
    pub fn combine(&mut self, workflow: &mut Workflow, first: StepId, second: StepId) -> bool {
        let is_done = self.change(workflow, Kind::Combine, Some(first), |workflow| {
            workflow.combine(first, second).is_ok()
        });
        if is_done {
            self.mixed(&[first, second]);
        }
        is_done
    }

    /// Splits a step as `Workflow::split` does.
    pub fn split(
        &mut self,
        workflow: &mut Workflow,
        id: StepId,
        at: EventId,
        instruction: Option<String>,
    ) -> Option<[StepId; 2]> {
        let [first, second] = self.change(workflow, Kind::Split, Some(id), |workflow| {
            workflow.split(id, at, instruction)
        })?;
        self.mixed(&[id, first, second]);
        Some([first, second])
    }

    /// Changes the annotations of an image as `Workflow::annotate` does. `step` is the one in which
    /// the user did it.
    pub fn annotate(
        &mut self,
        workflow: &mut Workflow,
        kind: Kind,
        step: Option<StepId>,
        image: AssetId,
        events: &[EventId],
        edit: impl FnOnce(&mut Annotations),
    ) -> bool {
        let has_changed = self.change(workflow, kind, step, |workflow| {
            workflow.annotate(image, events, edit)
        });
        if has_changed && let Some(change) = self.changes.last_mut() {
            change.events = events.into();
        }
        has_changed
    }

    fn mixed(&mut self, steps: &[StepId]) {
        if let Some(change) = self.changes.last_mut() {
            change.mixed = steps.into();
        }
    }

    /// Reverses the last change. That is a change itself: it starts a new revision, and a step
    /// that is no longer what was reviewed needs review again. IDs that were issued meanwhile are
    /// not issued again. Returns the step it was about, which can be gone, or `None` if there is
    /// nothing to undo.
    pub fn undo(&mut self, workflow: &mut Workflow) -> Option<Option<StepId>> {
        let change = self.changes.pop()?;
        let step = change.step;
        let undone = self.go_to(change, workflow);
        self.undone.push(undone);
        Some(step)
    }

    /// Brings back what the last `undo` reversed, in the same way. Not possible any more after
    /// another change, a redaction or a deletion.
    pub fn redo(&mut self, workflow: &mut Workflow) -> Option<Option<StepId>> {
        let undone = self.undone.pop()?;
        let step = undone.step;
        let change = self.go_to(undone, workflow);
        self.changes.push(change);
        Some(step)
    }

    /// Goes to the version of a change. Returns the change that goes back from there.
    fn go_to(&mut self, change: Change, workflow: &mut Workflow) -> Change {
        self.is_typing = false;
        let current = self.version(workflow);
        let Change {
            kind,
            step,
            mixed,
            events,
            before,
        } = change;
        let now: HashMap<_, _> = workflow.steps.iter().map(|step| (step.id, step)).collect();
        let steps = before.steps.iter().map(|earlier| {
            let is_changed = step == Some(earlier.id);
            let decision = match now.get(&earlier.id) {
                Some(now) if now.has_content_of(earlier) => match (kind, now.decision()) {
                    (Kind::Exclusion, _) if is_changed => earlier.decision(),
                    (Kind::Move, Decision::Reviewed) if is_changed => Decision::NeedsReview,
                    // It can have been reviewed since.
                    (_, decision) => decision,
                },
                // If it was included since, that was undone before this.
                _ => unreviewed(earlier.decision()),
            };
            let mut step = Step::clone(earlier).with_decision(decision);
            // Its images do not look like what was reviewed.
            if decision == Decision::Reviewed && step.has_any_of(&events) {
                step.reopen();
            }
            step
        });
        workflow.steps = steps.collect();
        workflow.goal = before.goal;
        workflow.details = Arc::unwrap_or_clone(before.details);
        workflow.annotations = Arc::unwrap_or_clone(before.annotations);
        workflow.count(true);
        Change {
            kind,
            step,
            mixed,
            events,
            before: current,
        }
    }

    /// Forgets everything about a step that was deleted for good. Before it was combined or split,
    /// what it said was part of other steps, so nothing from before that can be undone any more.
    /// Also forgets the annotations of images that were deleted with it, for which `is_there`
    /// returns false.
    pub fn forget_step(
        &mut self,
        id: StepId,
        workflow: &Workflow,
        is_there: impl Fn(AssetId) -> bool,
    ) {
        let is_mixed = |change: &Change| change.mixed.contains(&id);
        if let Some(last) = self.changes.iter().rposition(is_mixed) {
            self.changes.drain(..=last);
        }
        for change in &mut self.changes {
            change.before.steps.retain(|step| step.id != id);
            let annotations = &mut change.before.annotations;
            if annotations.keys().any(|image| !is_there(*image)) {
                Arc::make_mut(annotations).retain(|image, _| is_there(*image));
            }
        }
        self.forget_same(workflow);
    }

    /// Follows `Workflow::replace_image`. Do this before `redact`.
    pub fn replace_image(&mut self, old: AssetId, new: AssetId) {
        for change in &mut self.changes {
            if change.before.annotations.contains_key(&old) {
                replace_key(Arc::make_mut(&mut change.before.annotations), old, new);
            }
            if let Kind::Adjusting(image, _) = &mut change.kind
                && *image == old
            {
                *image = new;
            }
        }
    }

    /// Follows `Workflow::redact`, after that has changed `workflow`. `is_part` says whether a text
    /// has part of what is removed.
    pub fn redact(
        &mut self,
        workflow: &Workflow,
        events: &[EventId],
        rewrite: impl Fn(&str) -> Option<String>,
        is_part: impl Fn(&str) -> bool,
    ) {
        let events: HashSet<_> = events.iter().collect();
        let mut goal = workflow.goal.clone();
        // The next later version, and what that was made from.
        let mut details = (None, Arc::new(workflow.details.clone()));
        let mut annotations = workflow.annotations.clone();
        // What the annotations of the next later version were made from, and those.
        let mut last_annotations: Option<[Arc<BTreeMap<_, _>>; 2]> = None;
        // The next later version of each step, and what that was made from.
        let mut later: HashMap<StepId, (Option<Arc<Step>>, Arc<Step>)> = workflow
            .steps
            .iter()
            .map(|step| (step.id, (None, Arc::new(step.clone()))))
            .collect();
        for change in self.changes.iter_mut().rev() {
            let before = &mut change.before;
            if let Some(text) = &mut before.goal {
                if let Some(new) = rewrite(text) {
                    *text = new;
                } else if is_part(text) {
                    before.goal.clone_from(&goal);
                }
            }
            goal.clone_from(&before.goal);
            if !matches!(&details.0, Some(original) if Arc::ptr_eq(original, &before.details)) {
                let mut new = Details::clone(&before.details);
                new.rewrite_earlier(&rewrite, &is_part, &details.1);
                details = (Some(before.details.clone()), Arc::new(new));
            }
            before.details = details.1.clone();
            match &last_annotations {
                Some([original, done]) if Arc::ptr_eq(original, &before.annotations) => {
                    before.annotations = done.clone();
                }
                _ => {
                    let original = before.annotations.clone();
                    let mut new = BTreeMap::clone(&original);
                    for (image, earlier) in &mut new {
                        earlier.rewrite_earlier(&rewrite, &is_part, annotations.get(image));
                        // Also for a version before one without annotations.
                        annotations.insert(*image, earlier.clone());
                    }
                    before.annotations = Arc::new(new);
                    last_annotations = Some([original, before.annotations.clone()]);
                }
            }
            for step in &mut before.steps {
                let known = later.get(&step.id);
                if let Some((Some(original), done)) = known
                    && Arc::ptr_eq(original, step)
                {
                    *step = done.clone();
                    continue;
                }
                let original = step.clone();
                let mut new = Step::clone(step);
                let has_event = new.source_events.iter().any(|event| events.contains(event));
                let known = known.map(|(_, step)| &**step);
                if new.rewrite_earlier(&rewrite, &is_part, known) || has_event {
                    new.reopen();
                }
                if new != *original {
                    *step = Arc::new(new);
                }
                later.insert(step.id, (Some(original), step.clone()));
            }
        }
        self.forget_same(workflow);
    }

    /// Drops the changes that make no difference any more.
    fn forget_same(&mut self, workflow: &Workflow) {
        self.is_typing = false;
        self.undone.clear();
        let mut later = self.version(workflow);
        let mut kept = Vec::new();
        for change in std::mem::take(&mut self.changes).into_iter().rev() {
            if !change.before.is_same(&later, &change) {
                later = change.before.clone();
                kept.push(change);
            }
        }
        kept.reverse();
        self.changes = kept;
    }

    fn version(&self, workflow: &Workflow) -> Version {
        let last = self.changes.last().map(|change| &change.before);
        let details = match last {
            Some(last) if *last.details == workflow.details => last.details.clone(),
            _ => Arc::new(workflow.details.clone()),
        };
        let annotations = match last {
            Some(last) if *last.annotations == workflow.annotations => last.annotations.clone(),
            _ => Arc::new(workflow.annotations.clone()),
        };
        let known: HashMap<_, _> = last
            .into_iter()
            .flat_map(|version| &version.steps)
            .map(|step| (step.id, step))
            .collect();
        let steps = workflow.steps.iter().map(|step| match known.get(&step.id) {
            Some(known) if ***known == *step => Arc::clone(known),
            _ => Arc::new(step.clone()),
        });
        Version {
            goal: workflow.goal.clone(),
            details,
            steps: steps.collect(),
            annotations,
        }
    }
}

/// An excluded step is included only on request.
fn unreviewed(decision: Decision) -> Decision {
    match decision {
        Decision::Excluded => Decision::Excluded,
        _ => Decision::NeedsReview,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ApprovalGate, BranchNote, CannotCombine, Mark, Requirement, Spot};

    fn e(id: u64) -> EventId {
        EventId(id)
    }

    /// Four reviewed steps with an event each, ready to export.
    fn reviewed() -> (Workflow, Vec<StepId>) {
        let mut workflow = Workflow::new(Some("Goal".into()));
        let ids: Vec<_> = (1..=4)
            .map(|n| workflow.add_step(format!("Do {n}"), vec![e(n)]))
            .collect();
        for id in &ids {
            workflow.decide(*id, Decision::Reviewed).unwrap();
        }
        assert!(workflow.confirm(true));
        (workflow, ids)
    }

    fn ids(workflow: &Workflow) -> Vec<u32> {
        workflow.steps().iter().map(|step| step.id.0).collect()
    }

    fn undecided(workflow: &Workflow) -> Vec<u32> {
        workflow.undecided().map(|step| step.id.0).collect()
    }

    type Content = (Option<String>, Vec<(StepId, crate::Authored, Vec<EventId>)>);

    /// The parts that undoing brings back exactly.
    fn content(workflow: &Workflow) -> Content {
        let steps = workflow.steps().iter();
        let steps =
            steps.map(|step| (step.id, step.authored().clone(), step.source_events.clone()));
        (workflow.goal.clone(), steps.collect())
    }

    #[test]
    fn combining_keeps_every_event_and_every_text() {
        let (mut workflow, id) = reviewed();
        let gate = |name: &str| {
            Some(ApprovalGate {
                name: name.into(),
                instruction: "Ask".into(),
            })
        };
        workflow.edit_step(id[1], |step| {
            step.title = Some("Two".into());
            step.expected_outcome = Some("Same".into());
            step.approval_gate = gate("Price");
        });
        workflow.edit_step(id[2], |step| {
            step.instruction = "Do 3!".into();
            step.observed_outcome = Some("Seen".into());
            step.expected_outcome = Some("Same".into());
            step.approval_gate = gate("Date");
        });
        // The later event comes first in the guide.
        assert!(workflow.move_step(id[2], 1));
        assert_eq!(workflow.combine(id[2], id[1]), Ok(()));
        assert_eq!(ids(&workflow), [1, 3, 4]);
        let step = workflow.step(id[2]).unwrap();
        assert_eq!(step.source_events, [e(2), e(3)]);
        let authored = step.authored();
        assert_eq!(authored.title.as_deref(), Some("Two"));
        assert_eq!(authored.instruction, "Do 3! Do 2");
        assert_eq!(authored.expected_outcome.as_deref(), Some("Same"));
        assert_eq!(authored.observed_outcome.as_deref(), Some("Seen"));
        let gate = authored.approval_gate.as_ref().unwrap();
        assert_eq!((&*gate.name, &*gate.instruction), ("Date. Price", "Ask"));
        assert_eq!(undecided(&workflow), [3]);
    }

    #[test]
    fn only_adjacent_steps_of_the_same_origin_can_be_combined() {
        let (mut workflow, id) = reviewed();
        let added = workflow.insert_step_after(id[3]).unwrap();
        let other = workflow.insert_step_after(added).unwrap();
        let before = workflow.clone();
        for (first, second) in [
            (id[0], id[2]),
            (id[1], id[0]),
            (id[0], id[0]),
            (other, id[0]),
        ] {
            let refused = workflow.combine(first, second);
            assert_eq!(refused, Err(CannotCombine::NotAdjacent));
        }
        let refused = workflow.combine(id[3], added);
        assert_eq!(refused, Err(CannotCombine::OnlyOneRecorded));
        assert_eq!(workflow, before);
        assert_eq!(workflow.combine(added, other), Ok(()));
        assert!(workflow.step(added).unwrap().is_human_authored());
    }

    #[test]
    fn a_step_is_split_only_between_its_events_and_into_new_ones() {
        let (mut workflow, id) = reviewed();
        assert_eq!(workflow.split(id[0], e(1), Some("x".into())), None);
        workflow.combine(id[0], id[1]).unwrap();
        workflow.combine(id[0], id[2]).unwrap();
        workflow.edit_step(id[0], |step| {
            step.title = Some("All".into());
            step.expected_outcome = Some("Done".into());
            step.approval_gate = Some(ApprovalGate::default());
        });
        let before = workflow.clone();
        for at in [e(1), e(4)] {
            assert_eq!(workflow.split(id[0], at, Some("x".into())), None);
        }
        assert_eq!(workflow, before);

        let [first, second] = workflow.split(id[0], e(3), Some("Click 3".into())).unwrap();
        assert_eq!(ids(&workflow), [5, 6, 4]);
        let [first, second] = [first, second].map(|id| workflow.step(id).unwrap());
        assert_eq!(first.source_events, [e(1), e(2)]);
        assert_eq!(second.source_events, [e(3)]);
        assert_eq!(first.authored().title.as_deref(), Some("All"));
        assert!(first.authored().approval_gate.is_some());
        assert_eq!(first.authored().expected_outcome, None);
        assert_eq!(second.authored().instruction, "Click 3");
        assert_eq!(second.authored().expected_outcome.as_deref(), Some("Done"));
        assert_eq!(undecided(&workflow), [5, 6]);
        assert_eq!(workflow.conflicting_id(), None);
    }

    type Operation = fn(&mut History, &mut Workflow, &[StepId]);
    const OPERATIONS: [(Operation, &[u32]); 7] = [
        (
            |history, workflow, id| assert!(history.combine(workflow, id[0], id[1])),
            &[1],
        ),
        (
            |history, workflow, id| {
                assert!(
                    history.change(workflow, Kind::Move, Some(id[3]), |workflow| {
                        workflow.move_step(id[3], 0)
                    })
                );
            },
            &[4],
        ),
        (
            |history, workflow, id| {
                let add = |workflow: &mut Workflow| workflow.insert_step_after(id[1]);
                history
                    .change(workflow, Kind::Add, Some(id[1]), add)
                    .unwrap();
            },
            &[5],
        ),
        (
            |history, workflow, id| {
                history.change(workflow, Kind::Exclusion, Some(id[2]), |workflow| {
                    workflow.decide(id[2], Decision::Excluded).unwrap()
                });
            },
            &[],
        ),
        (
            |history, workflow, id| {
                history.change(workflow, Kind::Typing("title"), Some(id[2]), |workflow| {
                    workflow.edit_step(id[2], |step| step.title = Some("T".into()))
                });
            },
            &[3],
        ),
        (
            |history, workflow, _| {
                history.change(workflow, Kind::Typing("goal"), None, |workflow| {
                    workflow.set_goal("Other")
                });
            },
            &[],
        ),
        (
            |history, workflow, id| {
                assert!(history.combine(workflow, id[2], id[3]));
                history
                    .split(workflow, id[2], e(4), Some("Do 4".into()))
                    .unwrap();
            },
            &[5, 6],
        ),
    ];

    #[test]
    fn every_operation_reopens_what_it_affects_and_can_be_undone() {
        for (operation, affected) in OPERATIONS {
            let (mut workflow, id) = reviewed();
            let original = content(&workflow);
            let mut history = History::default();
            operation(&mut history, &mut workflow, &id);
            assert_eq!(undecided(&workflow), affected);
            assert!(workflow.remaining().contains(&Requirement::Confirmation));

            let (issued, mut revision) = (workflow.last_step, workflow.revision);
            let changed = content(&workflow);
            while history.undo(&mut workflow).is_some() {
                assert!(workflow.revision > revision);
                revision = workflow.revision;
            }
            assert_eq!(content(&workflow), original);
            while history.redo(&mut workflow).is_some() {
                assert!(workflow.revision > revision);
                revision = workflow.revision;
            }
            assert_eq!(content(&workflow), changed);
            assert_eq!(undecided(&workflow), affected);
            while history.undo(&mut workflow).is_some() {}
            assert_eq!(content(&workflow), original);
            // Going back is a change as well, and never brings an old confirmation back.
            assert!(workflow.remaining().contains(&Requirement::Confirmation));
            assert_eq!(workflow.insert_step_after(id[0]), Some(StepId(issued + 1)));
        }
    }

    #[test]
    fn undo_has_no_limit_and_one_run_of_typing_is_one_change() {
        let (mut workflow, id) = reviewed();
        let original = content(&workflow);
        let mut history = History::default();
        for round in 0..2000 {
            for letter in ["a", "b"] {
                history.change(
                    &mut workflow,
                    Kind::Typing("title"),
                    Some(id[1]),
                    |workflow| {
                        workflow
                            .edit_step(id[1], |step| step.title = Some(format!("{round}{letter}")))
                    },
                );
            }
            history.end_typing();
        }
        history.undo(&mut workflow);
        let title = workflow.step(id[1]).unwrap().authored().title.clone();
        assert_eq!(title.as_deref(), Some("1998b"));
        let mut count = 1;
        while let Some(step) = history.undo(&mut workflow) {
            assert_eq!(step, Some(id[1]));
            count += 1;
        }
        assert_eq!(count, 2000);
        assert_eq!(content(&workflow), original);
    }

    #[test]
    fn undo_never_calls_something_reviewed_that_was_not() {
        let (mut workflow, id) = reviewed();
        let mut history = History::default();
        let decide = |workflow: &mut Workflow, id, decision| workflow.decide(id, decision).unwrap();
        history.change(&mut workflow, Kind::Edit, Some(id[0]), |workflow| {
            workflow.edit_step(id[0], |step| step.title = Some("New".into()))
        });
        decide(&mut workflow, id[0], Decision::Reviewed);
        history.change(&mut workflow, Kind::Exclusion, Some(id[1]), |workflow| {
            decide(workflow, id[1], Decision::Excluded)
        });
        decide(&mut workflow, id[2], Decision::NeedsReview);
        // The exclusion alone goes, and the step is what was reviewed before.
        history.undo(&mut workflow);
        assert_eq!(undecided(&workflow), [3]);
        // The title that was reviewed goes too.
        history.undo(&mut workflow);
        assert_eq!(undecided(&workflow), [1, 3]);
    }

    fn all(history: &History) -> String {
        format!("{history:?}")
    }

    #[test]
    fn a_deleted_step_is_gone_from_the_past_and_the_rest_can_be_undone() {
        let (mut workflow, id) = reviewed();
        let mut history = History::default();
        let title = |history: &mut History, workflow: &mut Workflow, id, title: &str| {
            history.change(workflow, Kind::Edit, Some(id), |workflow| {
                workflow.edit_step(id, |step| step.title = Some(title.into()))
            });
        };
        title(&mut history, &mut workflow, id[0], "Mine");
        title(&mut history, &mut workflow, id[1], "Secret");
        history.change(&mut workflow, Kind::Move, Some(id[1]), |workflow| {
            workflow.move_step(id[1], 0)
        });
        workflow.remove_step(id[1]);
        history.forget_step(id[1], &workflow, |_| true);
        assert!(!all(&history).contains("Secret") && !all(&history).contains("Do 2"));
        // Only the title of the other step is left to undo.
        assert_eq!(history.undo(&mut workflow), Some(Some(id[0])));
        assert_eq!(workflow.step(id[0]).unwrap().authored().title, None);
        assert_eq!(ids(&workflow), [1, 3, 4]);
        assert_eq!(history.undo(&mut workflow), None);
    }

    #[test]
    fn nothing_from_before_a_deleted_step_was_combined_or_split_can_be_undone() {
        let (mut workflow, id) = reviewed();
        let mut history = History::default();
        assert!(history.combine(&mut workflow, id[0], id[1]));
        let [_, second] = history
            .split(&mut workflow, id[0], e(2), Some("Do 2".into()))
            .unwrap();
        history.change(&mut workflow, Kind::Move, Some(id[3]), |workflow| {
            workflow.move_step(id[3], 0)
        });
        workflow.remove_step(second);
        history.forget_step(second, &workflow, |_| true);
        assert!(!all(&history).contains("EventId(2)"));
        assert!(history.undo(&mut workflow).is_some());
        assert_eq!(ids(&workflow), [5, 3, 4]);
        assert_eq!(history.undo(&mut workflow), None);
    }

    #[test]
    fn redacted_text_is_gone_from_the_past_and_other_edits_can_be_undone() {
        let (mut workflow, id) = reviewed();
        let mut history = History::default();
        // Saved with a pause while the secret was being typed.
        for title in ["For Zanzi", "For Zanzibar", "For Zanzib", "Other"] {
            history.change(
                &mut workflow,
                Kind::Typing("title"),
                Some(id[0]),
                |workflow| workflow.edit_step(id[0], |step| step.title = Some(title.into())),
            );
            history.end_typing();
        }
        for goal in ["Zanzibar", "Trip"] {
            history.change(&mut workflow, Kind::Typing("goal"), None, |workflow| {
                workflow.set_goal(goal)
            });
            history.end_typing();
        }
        assert!(history.combine(&mut workflow, id[1], id[2]));
        history.change(&mut workflow, Kind::Exclusion, Some(id[3]), |workflow| {
            workflow.decide(id[3], Decision::Excluded).unwrap()
        });

        let rewrite = |text: &str| {
            text.contains("Zanzibar")
                .then(|| text.replace("Zanzibar", "X"))
        };
        workflow.redact(&[e(4)], rewrite);
        history.redact(&workflow, &[e(4)], rewrite, |text| text.contains("Zanz"));
        assert!(!all(&history).contains("Zanz"), "{history:?}");

        // The redaction has reopened the excluded step, so that is nothing to undo any more.
        assert_eq!(history.last(), Some(Kind::Combine));
        history.undo(&mut workflow);
        assert_eq!(ids(&workflow), [1, 2, 3, 4]);
        history.undo(&mut workflow);
        assert_eq!(workflow.goal.as_deref(), Some("X"));
        history.undo(&mut workflow);
        assert_eq!(workflow.goal.as_deref(), Some("Goal"));
        let title = |workflow: &Workflow| workflow.step(id[0]).unwrap().authored().title.clone();
        history.undo(&mut workflow);
        assert_eq!(title(&workflow).as_deref(), Some("For X"));
        history.undo(&mut workflow);
        assert_eq!(title(&workflow), None);
        assert_eq!(history.undo(&mut workflow), None);
    }

    fn note(condition: &str, outcome: &str) -> BranchNote {
        BranchNote {
            condition: condition.into(),
            outcome: outcome.into(),
        }
    }

    #[test]
    fn combining_and_splitting_keep_every_branch_note() {
        let (mut workflow, id) = reviewed();
        let (late, full) = (note("It is late", "Wait"), note("It is full", "Stop"));
        workflow.edit_step(id[0], |step| step.branch_notes = vec![late.clone()]);
        workflow.edit_step(id[1], |step| {
            step.branch_notes = vec![late.clone(), full.clone()];
        });
        workflow.combine(id[0], id[1]).unwrap();
        let notes = |workflow: &Workflow, id| {
            let step: &Step = workflow.step(id).unwrap();
            step.authored().branch_notes.clone()
        };
        assert_eq!(notes(&workflow, id[0]), [late.clone(), full.clone()]);
        let [first, second] = workflow.split(id[0], e(2), Some("Do 2".into())).unwrap();
        assert_eq!(notes(&workflow, first), [late, full]);
        assert_eq!(notes(&workflow, second), []);
    }

    #[test]
    fn details_and_branch_notes_can_be_undone_but_never_bring_back_what_was_redacted() {
        let (mut workflow, id) = reviewed();
        let mut history = History::default();
        let ask = |history: &mut History, workflow: &mut Workflow, questions: &[&str]| {
            history.change(workflow, Kind::Edit, None, |workflow| {
                workflow.edit_details(|details| {
                    details.questions = questions.iter().map(|text| text.to_string()).collect();
                })
            });
        };
        let trigger = |history: &mut History, workflow: &mut Workflow, text: &str| {
            history.change(workflow, Kind::Edit, None, |workflow| {
                workflow.edit_details(|details| details.trigger = Some(text.into()))
            });
        };
        ask(&mut history, &mut workflow, &["Why?"]);
        ask(&mut history, &mut workflow, &["Why?", "Is Zanzi"]);
        ask(&mut history, &mut workflow, &["Why?", "Is Zanzibar far?"]);
        ask(&mut history, &mut workflow, &["Why?"]);
        trigger(&mut history, &mut workflow, "To Zanzi");
        trigger(&mut history, &mut workflow, "To Zanzibar");
        for notes in [
            vec![note("In Zanzi", "Wait")],
            vec![note("In Zanzibar", "Wait")],
            vec![note("In Zanzib", "Wait"), note("Late", "Stop")],
            vec![],
        ] {
            history.change(&mut workflow, Kind::Edit, Some(id[0]), |workflow| {
                workflow.edit_step(id[0], |step| step.branch_notes = notes)
            });
        }

        let rewrite = |text: &str| {
            text.contains("Zanzibar")
                .then(|| text.replace("Zanzibar", "X"))
        };
        workflow.redact(&[], rewrite);
        history.redact(&workflow, &[], rewrite, |text| text.contains("Zanz"));
        assert!(!all(&history).contains("Zanz"), "{history:?}");
        assert_eq!(workflow.details().trigger.as_deref(), Some("To X"));

        let notes = |workflow: &Workflow| {
            let step = workflow.step(id[0]).unwrap();
            step.authored().branch_notes.clone()
        };
        history.undo(&mut workflow);
        assert_eq!(notes(&workflow), [note("", "Wait"), note("Late", "Stop")]);
        history.undo(&mut workflow);
        assert_eq!(notes(&workflow), [note("In X", "Wait")]);
        history.undo(&mut workflow);
        assert_eq!(notes(&workflow), []);
        // The unfinished version is the same as the finished one now.
        history.undo(&mut workflow);
        assert_eq!(workflow.details().trigger, None);
        assert_eq!(workflow.details().questions, ["Why?"]);
        history.undo(&mut workflow);
        assert_eq!(workflow.details().questions, ["Why?", "Is X far?"]);
        history.undo(&mut workflow);
        assert_eq!(workflow.details().questions, ["Why?"]);
        history.undo(&mut workflow);
        assert_eq!(*workflow.details(), Details::default());
        assert_eq!(history.undo(&mut workflow), None);
    }

    #[test]
    fn a_text_entry_stays_open_through_combining_and_splitting() {
        let mut workflow = Workflow::default();
        let click = workflow.add_step("Click 1", vec![e(1)]);
        let entry = workflow.add_text_entry(vec![e(2)]);
        let other = workflow.add_text_entry(vec![e(3)]);
        let refused = Err(CannotCombine::NeedsInput);
        assert_eq!(workflow.combine(click, entry), refused);
        assert_eq!(workflow.combine(entry, other), refused);
        workflow.decide(entry, Decision::Excluded).unwrap();
        assert_eq!(workflow.combine(click, entry), refused);

        for id in [entry, other] {
            workflow.edit_step(id, |step| step.instruction = format!("Enter {id}"));
        }
        let mut entries = workflow.clone();
        assert_eq!(entries.combine(entry, other), Ok(()));
        assert!(entries.step(entry).unwrap().is_text_entry());

        // Part of the instruction is what was recorded.
        assert_eq!(workflow.combine(click, entry), Ok(()));
        assert!(!workflow.step(click).unwrap().is_text_entry());
        let [first, second] = workflow.split(click, e(2), None).unwrap();
        let first = workflow.step(first).unwrap();
        assert_eq!(first.authored().instruction, "Click 1. Enter step-002");
        assert!(workflow.step(second).unwrap().needs_input());
        assert!(workflow.remaining().contains(&Requirement::TextEntries));
    }

    fn label(text: &str) -> Mark {
        Mark::Label {
            at: Spot { x: 1, y: 2 },
            text: text.into(),
        }
    }

    fn put(history: &mut History, workflow: &mut Workflow, image: u64, text: &str) {
        let step = Some(workflow.steps()[0].id);
        assert!(history.annotate(
            workflow,
            Kind::Annotation,
            step,
            AssetId(image),
            // Used by the first two steps.
            &[e(1), e(2)],
            |all| all.marks = vec![label(text)],
        ));
    }

    fn texts(workflow: &Workflow, image: u64) -> Vec<&str> {
        let annotations = workflow.annotations(AssetId(image)).into_iter();
        annotations.flat_map(Annotations::texts).collect()
    }

    #[test]
    fn annotations_are_undone_and_redone_and_reopen_every_step_with_the_image() {
        let (mut workflow, id) = reviewed();
        let mut history = History::default();
        put(&mut history, &mut workflow, 1, "One");
        put(&mut history, &mut workflow, 1, "Two");
        let review = |workflow: &mut Workflow| {
            for id in &id {
                workflow.decide(*id, Decision::Reviewed).unwrap();
            }
        };
        for (is_undo, expected) in [
            (true, vec!["One"]),
            (true, vec![]),
            (false, vec!["One"]),
            (false, vec!["Two"]),
        ] {
            review(&mut workflow);
            let step = if is_undo {
                history.undo(&mut workflow)
            } else {
                history.redo(&mut workflow)
            };
            assert_eq!(step, Some(Some(id[0])));
            assert_eq!(texts(&workflow, 1), expected);
            assert_eq!(undecided(&workflow), [1, 2]);
        }
        assert_eq!(history.redo(&mut workflow), None);

        // Any other change takes the place of what was undone.
        history.undo(&mut workflow);
        assert_eq!(history.last_undone(), Some(Kind::Annotation));
        put(&mut history, &mut workflow, 1, "Three");
        assert_eq!(history.redo(&mut workflow), None);
        assert_eq!(texts(&workflow, 1), ["Three"]);
    }

    #[test]
    fn adjusting_one_annotation_without_a_break_is_one_change() {
        let (mut workflow, id) = reviewed();
        let mut history = History::default();
        put(&mut history, &mut workflow, 1, "");
        for (mark, text) in [(0, "a"), (0, "ab"), (1, "c"), (1, "cd")] {
            let kind = Kind::Adjusting(AssetId(1), AnnotationId::Mark(mark));
            let write = |all: &mut Annotations| all.marks = vec![label(text)];
            history.annotate(&mut workflow, kind, Some(id[0]), AssetId(1), &[e(1)], write);
        }
        history.undo(&mut workflow);
        assert_eq!(texts(&workflow, 1), ["ab"]);
        history.undo(&mut workflow);
        assert_eq!(texts(&workflow, 1), [""]);
    }

    #[test]
    fn neither_undo_nor_redo_brings_back_a_removed_annotation() {
        let (mut workflow, id) = reviewed();
        let mut history = History::default();
        for text in ["For Zanzi", "For Zanzibar", "Other"] {
            put(&mut history, &mut workflow, 1, text);
        }
        put(&mut history, &mut workflow, 2, "Zanzibar");
        put(&mut history, &mut workflow, 3, "Zanzibar again");
        history.undo(&mut workflow);
        assert!(history.last_undone().is_some());

        let rewrite = |text: &str| {
            text.contains("Zanzibar")
                .then(|| text.replace("Zanzibar", "X"))
        };
        workflow.replace_image(AssetId(1), AssetId(9));
        workflow.redact(&[e(1), e(2)], rewrite);
        history.replace_image(AssetId(1), AssetId(9));
        history.redact(&workflow, &[e(1), e(2)], rewrite, |text| {
            text.contains("Zanz")
        });
        assert!(!all(&history).contains("Zanz"), "{history:?}");
        assert!(!all(&history).contains("AssetId(1)"));
        assert_eq!(history.redo(&mut workflow), None);
        assert_eq!(texts(&workflow, 2), ["X"]);
        assert_eq!(texts(&workflow, 9), ["Other"]);

        // The second image goes with its step.
        workflow.remove_step(id[1]);
        let is_there = |image| image != AssetId(2);
        workflow.forget_images(is_there);
        history.forget_step(id[1], &workflow, is_there);
        assert!(!all(&history).contains("AssetId(2)"), "{history:?}");
        history.undo(&mut workflow);
        // The unfinished version is the same as the finished one now.
        assert_eq!(texts(&workflow, 9), ["For X"]);
        history.undo(&mut workflow);
        assert_eq!(workflow.annotated_images().count(), 0);
        assert_eq!(history.undo(&mut workflow), None);
    }
}
