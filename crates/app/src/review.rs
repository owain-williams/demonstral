//! The review workspace: steps on the left, their evidence in the centre, and what the user
//! writes and decides about them on the right. The timeline is below them.

mod annotation;
mod details;
mod evidence;
mod export;
mod inputs;
mod preview;
mod redaction;
mod saver;
mod structure;
mod timeline;

use std::{collections::HashMap, ops::Range, sync::Arc, thread, time::Duration};

use demonstral_engine::{
    Action, Event, Image, Screenshot, SessionState, before_and_after, is_own_instruction,
};
use demonstral_exporter::visible_area;
use demonstral_model::{ApprovalGate, AssetId, Authored, Decision, Kind, Step, StepId};
use demonstral_storage::{Error, Session, SessionStore};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    HighlightStyle, KeyBinding, ObjectFit, PathBuilder, Pixels, PromptButton, PromptLevel,
    RenderImage, Rgba, Role, ScrollHandle, ScrollStrategy, SharedString, Stateful, StyledText,
    Subscription, Task, Toggled, UniformListScrollHandle, Window, actions, canvas, div, img, point,
    prelude::*, px, relative, text, uniform_list,
};

use crate::{
    library::recording_availability,
    scrolling::{self, follow},
    system::{Services, System},
    text_input::{Edited, TextInput},
    theme::{self, TOKENS},
    ui, workspace,
};
use annotation::{Annotating, Drawn};
use details::Details;
use evidence::Mark;
use export::Export;
use inputs::Inputs;
use redaction::{Draft, TextEdit};
use saver::Saver;
#[cfg(test)]
pub use structure::origin;
#[cfg(test)]
pub use timeline::TICK;
use timeline::TimelineView;

/// How long to wait for more typing before saving.
const SAVE_DELAY: Duration = Duration::from_millis(400);

/// Below this the three panes and the timeline do not fit, and are stacked instead.
const WIDE: (Pixels, Pixels) = (px(900.), px(680.));
/// Heads the details of each event of a step that has several.
const EVENT: &str = "Event";
const LIST_WIDTH: Pixels = px(232.);
const DETAILS_WIDTH: Pixels = px(320.);
const ROW_HEIGHT: Pixels = px(104.);
/// Narrowest centre pane in which two images next to each other can still be made out.
const SIDE_BY_SIDE: Pixels = px(440.);
/// How many undecided steps are listed by ID. The list itself marks all of them.
const MOST_LISTED: usize = 8;

actions!(
    review,
    [
        PreviousStep,
        NextStep,
        FirstStep,
        LastStep,
        MoveStepUp,
        MoveStepDown,
    ]
);

pub fn key_bindings() -> impl IntoIterator<Item = KeyBinding> {
    let steps = Some("StepList");
    [
        KeyBinding::new("up", PreviousStep, steps),
        KeyBinding::new("down", NextStep, steps),
        KeyBinding::new("home", FirstStep, steps),
        KeyBinding::new("end", LastStep, steps),
        KeyBinding::new("alt-up", MoveStepUp, steps),
        KeyBinding::new("alt-down", MoveStepDown, steps),
    ]
    .into_iter()
    .chain(redaction::key_bindings())
    .chain(timeline::key_bindings())
}

/// A text the user can write about a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Title,
    Instruction,
    Rationale,
    Expected,
    Observed,
    GateName,
    GateInstruction,
}

impl Field {
    const ALL: [Self; 7] = [
        Self::Title,
        Self::Instruction,
        Self::Rationale,
        Self::Expected,
        Self::Observed,
        Self::GateName,
        Self::GateInstruction,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Title => "Title (optional)",
            Self::Instruction => "Instruction",
            Self::Rationale => "Rationale (optional)",
            Self::Expected => "Expected outcome",
            Self::Observed => "Observed outcome",
            Self::GateName => "Gate name",
            Self::GateInstruction => "What to approve",
        }
    }

    /// Only where the label does not say enough: the more fields fit next to the evidence, the
    /// better.
    fn hint(self) -> Option<&'static str> {
        match self {
            Self::Title | Self::Rationale | Self::Expected => None,
            Self::Instruction => Some("What to do. It starts from what was recorded."),
            Self::Observed => Some("What you confirm did happen."),
            Self::GateName => Some("Such as “Confirm the price”."),
            Self::GateInstruction => Some("What the person has to check before going on."),
        }
    }

    /// Where the text comes from, for those that could be mistaken for a recorded result.
    fn origin(self, is_empty: bool) -> Option<&'static str> {
        match self {
            Self::Expected => Some("Human-authored"),
            Self::Observed if is_empty => Some("Not confirmed yet"),
            Self::Observed => Some("Human-confirmed"),
            _ => None,
        }
    }

    fn selector(self) -> &'static str {
        match self {
            Self::Title => "field-title",
            Self::Instruction => "field-instruction",
            Self::Rationale => "field-rationale",
            Self::Expected => "field-expected",
            Self::Observed => "field-observed",
            Self::GateName => "field-gate-name",
            Self::GateInstruction => "field-gate-instruction",
        }
    }

    fn read(self, step: &Authored) -> &str {
        let gate = step.approval_gate.as_ref();
        match self {
            Self::Title => step.title.as_deref(),
            Self::Instruction => Some(&*step.instruction),
            Self::Rationale => step.rationale.as_deref(),
            Self::Expected => step.expected_outcome.as_deref(),
            Self::Observed => step.observed_outcome.as_deref(),
            Self::GateName => gate.map(|gate| &*gate.name),
            Self::GateInstruction => gate.map(|gate| &*gate.instruction),
        }
        .unwrap_or_default()
    }

    /// Blank texts are tidied up by the model.
    fn write(self, step: &mut Authored, text: String) {
        match self {
            Self::Title => step.title = Some(text),
            Self::Instruction => step.instruction = text,
            Self::Rationale => step.rationale = Some(text),
            Self::Expected => step.expected_outcome = Some(text),
            Self::Observed => step.observed_outcome = Some(text),
            Self::GateName | Self::GateInstruction => {
                // The fields are shown only while there is a gate.
                if let Some(gate) = &mut step.approval_gate {
                    if self == Self::GateName {
                        gate.name = text;
                    } else {
                        gate.instruction = text;
                    }
                }
            }
        }
    }
}

/// The fields of the selected step.
struct Editor {
    step: StepId,
    /// In the order of `Field::ALL`.
    inputs: Vec<Entity<TextInput>>,
    notes: details::List,
    _edits: Vec<Subscription>,
}

impl Editor {
    fn input(&self, field: Field) -> &Entity<TextInput> {
        &self.inputs[field as usize]
    }
}

enum Picture {
    Loading(#[expect(dead_code, reason = "dropping it cancels loading")] Task<()>),
    Shown(Arc<RenderImage>),
    /// Completes "The image cannot be shown: …".
    Problem(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saving {
    Saved,
    Waiting,
    Failed(SharedString),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Before,
    After,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Self::Before => "Before",
            Self::After => "After",
        }
    }
}

/// One element of a scrolling pane, and what has the keyboard focus in it, if anything can.
type Part = (Option<FocusHandle>, AnyElement);

pub struct Review {
    store: SessionStore,
    system: Arc<dyn System>,
    session: Session,
    saver: Arc<Saver>,
    saving: Saving,
    /// Replacing this puts off saving.
    _autosave: Task<()>,
    goal: Entity<TextInput>,
    _goal_edits: Subscription,
    details: Details,
    inputs: Inputs,
    editor: Option<Editor>,
    /// Those of the selected step only, because each can take up many megabytes.
    pictures: HashMap<AssetId, Picture>,
    /// The same images with their annotations, for those that have any.
    drawn: HashMap<AssetId, Drawn>,
    shows_large_images: bool,
    /// Present while an image is being redacted.
    draft: Option<Draft>,
    /// Present while an image is being annotated.
    annotating: Option<Annotating>,
    /// Present while a captured text is being replaced or removed.
    text_edit: Option<TextEdit>,
    /// The export screen, which takes the place of the panes while it is open.
    export: Export,
    timeline: TimelineView,
    list_focus: FocusHandle,
    list_scroll: UniformListScrollHandle,
    evidence_focus: FocusHandle,
    evidence_scroll: ScrollHandle,
    gate_focus: FocusHandle,
    decision_focus: FocusHandle,
    exclusion_focus: FocusHandle,
    deletion_focus: FocusHandle,
    undo_focus: FocusHandle,
    redo_focus: FocusHandle,
    /// Around the controls that change the order and the grouping.
    structure_focus: FocusHandle,
    details_scroll: ScrollHandle,
    /// Whether the panes were side by side when they were drawn last.
    is_wide: bool,
    /// What was last scrolled into view because it got the focus.
    followed: Option<FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

impl Review {
    pub fn new(services: Services, session: Session, cx: &mut Context<Self>) -> Self {
        let Services { store, system, .. } = services;
        let (goal, goal_edits) = Self::goal_input(&session, cx);
        let subscriptions = vec![
            cx.on_app_quit(|this, cx| {
                // Saving would wait for it.
                this.clear_preview(cx);
                this.save_before_exit();
                async {}
            }),
            // GPUI keeps images on the GPU until told otherwise.
            cx.on_release(|this, cx| {
                for (_, picture) in this.pictures.drain() {
                    drop_picture(picture, cx);
                }
                for (_, drawn) in this.drawn.drain() {
                    drawn.discard(cx);
                }
                this.clear_preview(cx);
            }),
        ];
        let details = Details::new(session.workflow.details(), false, cx);
        let inputs = Inputs::new(&session.workflow.details().parameters, false, cx);
        let tab_stop = || cx.focus_handle().tab_stop(true);
        let mut review = Self {
            saver: Arc::new(Saver::new(store.clone(), session.id)),
            store,
            system,
            saving: Saving::Saved,
            _autosave: Task::ready(()),
            goal,
            _goal_edits: goal_edits,
            details,
            inputs,
            editor: None,
            pictures: HashMap::new(),
            drawn: HashMap::new(),
            shows_large_images: false,
            draft: None,
            annotating: None,
            text_edit: None,
            export: Export::new(cx),
            timeline: TimelineView::new(&session, cx),
            list_focus: tab_stop(),
            list_scroll: UniformListScrollHandle::new(),
            evidence_focus: tab_stop(),
            evidence_scroll: ScrollHandle::new(),
            gate_focus: tab_stop(),
            decision_focus: tab_stop(),
            exclusion_focus: tab_stop(),
            deletion_focus: tab_stop(),
            undo_focus: tab_stop(),
            redo_focus: tab_stop(),
            structure_focus: cx.focus_handle(),
            details_scroll: ScrollHandle::new(),
            is_wide: true,
            followed: None,
            session,
            _subscriptions: subscriptions,
        };
        let workflow = &review.session.workflow;
        let first = workflow
            .undecided()
            .next()
            .or(workflow.steps().first())
            .map(|step| step.id);
        if let Some(first) = first {
            review.select(first, cx);
        }
        review
    }

    fn goal_input(session: &Session, cx: &mut Context<Self>) -> (Entity<TextInput>, Subscription) {
        let goal = session.workflow.goal.as_deref().unwrap_or_default();
        let input = cx.new(|cx| TextInput::wrapped("Goal", goal, cx));
        let edits = cx.subscribe(&input, |this, goal, _: &Edited, cx| {
            let Session {
                history, workflow, ..
            } = &mut this.session;
            let text = goal.read(cx).text();
            let kind = Kind::Typing("goal");
            if history.change(workflow, kind, None, |workflow| workflow.set_goal(text)) {
                this.changed(cx);
            }
        });
        (input, edits)
    }

    /// Fills every text field again after a redaction changed what the user wrote.
    fn show_written_again(&mut self, cx: &mut Context<Self>) {
        self.show_goal_again(cx);
        self.show_details_again(cx);
        self.show_inputs_again(cx);
        if let Some(editor) = &self.editor {
            self.edit_fields_of(editor.step, cx);
        }
    }

    fn show_details_again(&mut self, cx: &mut Context<Self>) {
        let details = self.session.workflow.details();
        self.details = Details::new(details, self.details.is_open, cx);
    }

    fn show_goal_again(&mut self, cx: &mut Context<Self>) {
        (self.goal, self._goal_edits) = Self::goal_input(&self.session, cx);
    }

    /// Where the keyboard starts, if there are any steps.
    pub fn list_focus(&self) -> &FocusHandle {
        &self.list_focus
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn saving(&self) -> &Saving {
        &self.saving
    }

    /// Returns only when everything is on disk, including a save already under way: the app is
    /// about to end, and GPUI would not wait long enough.
    pub fn save_before_exit(&self) {
        let saver = &self.saver;
        thread::scope(|scope| {
            // Nobody is left to tell if this fails.
            scope.spawn(|| saver.save().ok());
        });
    }

    /// Saves everything now. Returns whether that worked.
    pub fn save(&self, cx: &mut Context<Self>) -> Task<bool> {
        if !self.saver.is_waiting() && self.saving == Saving::Saved {
            return Task::ready(true);
        }
        let is_removing = self.saver.is_removal_waiting();
        let saver = self.saver.clone();
        let (store, id) = (self.store.clone(), self.session.id);
        let save = cx.background_spawn(async move {
            saver.save()?;
            Ok::<_, Error>(store.size(id).ok())
        });
        cx.spawn(async move |this, cx| {
            let saved = save.await;
            this.update(cx, |this, cx| {
                match saved {
                    Ok(size) => {
                        if let Some(size) = size {
                            this.session.size = size;
                        }
                        // Storage does the same.
                        if this.session.summary.state == SessionState::Completed {
                            this.session.summary.state = SessionState::Review;
                        }
                        this.session.modified = std::time::SystemTime::now();
                        if is_removing {
                            // A redacted image can have been looked for before it was there.
                            this.pictures
                                .retain(|_, picture| !matches!(picture, Picture::Problem(_)));
                            this.load_pictures(cx);
                        }
                        // Otherwise there were more edits meanwhile, and another save follows.
                        if !this.saver.is_waiting() {
                            this.saving = Saving::Saved;
                        }
                    }
                    Err(error) => this.saving = Saving::Failed(error.to_string().into()),
                }
                cx.notify();
                this.saving == Saving::Saved
            })
            .unwrap_or(false)
        })
    }

    /// The workflow was edited.
    fn changed(&mut self, cx: &mut Context<Self>) {
        // What the user is working on should stay on screen.
        self.timeline.pause();
        self.saver.put(self.session.workflow.clone());
        // A failure stays on screen until a save works.
        if self.saving == Saving::Saved {
            self.saving = Saving::Waiting;
        }
        self.workflow_changed(cx);
        self._autosave = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let save = this.update(cx, |this, cx| {
                // What is typed after a pause is undone by itself.
                this.session.history.end_typing();
                this.save(cx)
            });
            if let Ok(save) = save {
                save.await;
            }
        });
        cx.notify();
    }

    fn selected(&self) -> Option<(usize, &Step)> {
        let id = self.editor.as_ref()?.step;
        let steps = self.session.workflow.steps();
        let index = steps.iter().position(|step| step.id == id)?;
        Some((index, &steps[index]))
    }

    pub fn select_index(&mut self, index: usize, cx: &mut Context<Self>) {
        let step = self.session.workflow.steps().get(index);
        if let Some(id) = step.map(|step| step.id) {
            self.select(id, cx);
        }
    }

    /// The user chooses a step, which ends playing.
    fn select(&mut self, id: StepId, cx: &mut Context<Self>) {
        self.timeline.pause();
        let is_other = self.editor.as_ref().is_none_or(|editor| editor.step != id);
        if self.show_step(id, cx) {
            if is_other {
                self.details_scroll.set_offset(point(px(0.), px(0.)));
            }
            self.go_to_selected();
            cx.notify();
        }
    }

    /// Returns whether the step is shown now. Leaves the details where they are: in a small window
    /// they scroll together with the timeline, which can be what is in use.
    fn show_step(&mut self, id: StepId, cx: &mut Context<Self>) -> bool {
        if self.editor.as_ref().is_some_and(|editor| editor.step == id) {
            return true;
        }
        // Going on would lose the marked areas, and could look as if they had been applied.
        if self.has_marked_areas() {
            return false;
        }
        let steps = self.session.workflow.steps();
        let Some(index) = steps.iter().position(|step| step.id == id) else {
            return false;
        };
        self.draft = None;
        self.annotating = None;
        self.text_edit = None;
        self.edit_fields_of(id, cx);
        self.scroll_list_to(index);
        self.evidence_scroll.set_offset(point(px(0.), px(0.)));
        self.load_pictures(cx);
        cx.notify();
        true
    }

    fn scroll_list_to(&self, index: usize) {
        self.list_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
    }

    fn edit_fields_of(&mut self, id: StepId, cx: &mut Context<Self>) {
        let Some(step) = self.session.workflow.step(id) else {
            return;
        };
        let authored = step.authored();
        let inputs: Vec<_> = Field::ALL
            .into_iter()
            .map(|field| cx.new(|cx| TextInput::wrapped(field.label(), field.read(authored), cx)))
            .collect();
        let edits = Field::ALL
            .into_iter()
            .zip(&inputs)
            .map(|(field, input)| {
                cx.subscribe(input, move |this, input, _: &Edited, cx| {
                    let text = input.read(cx).text().to_string();
                    let kind = Kind::Typing(field.selector());
                    this.edit(id, kind, |step| field.write(step, text), cx);
                })
            })
            .collect();
        let notes = details::note_list(step, cx);
        self.editor = Some(Editor {
            step: id,
            inputs,
            notes,
            _edits: edits,
        });
    }

    fn edit(
        &mut self,
        id: StepId,
        kind: Kind,
        edit: impl FnOnce(&mut Authored),
        cx: &mut Context<Self>,
    ) {
        let Session {
            history, workflow, ..
        } = &mut self.session;
        if history.change(workflow, kind, Some(id), |workflow| {
            workflow.edit_step(id, edit)
        }) {
            self.changed(cx);
        }
    }

    fn decide(&mut self, decision: Decision, cx: &mut Context<Self>) {
        let Some((id, current)) = self.selected().map(|(_, step)| (step.id, step.decision()))
        else {
            return;
        };
        if decision == Decision::Reviewed && !self.obstacles().is_empty() {
            return;
        }
        let Session {
            history, workflow, ..
        } = &mut self.session;
        history.end_typing();
        // A review is a statement about what is there now, and is withdrawn with its own button.
        let is_changed = if structure::is_exclusion(current, decision) {
            history.change(workflow, Kind::Exclusion, Some(id), |workflow| {
                workflow.decide(id, decision)
            })
        } else {
            workflow.decide(id, decision)
        };
        if is_changed == Ok(true) {
            self.changed(cx);
        }
    }

    fn toggle_gate(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        // What was typed before the gate was turned off comes back with it.
        let text = |field| editor.input(field).read(cx).text().to_string();
        let gate = ApprovalGate {
            name: text(Field::GateName),
            instruction: text(Field::GateInstruction),
        };
        self.edit(
            editor.step,
            Kind::Edit,
            |step| {
                step.approval_gate = match step.approval_gate {
                    Some(_) => None,
                    None => Some(gate),
                };
            },
            cx,
        );
    }

    fn confirm_deletion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const DELETE: usize = 1;
        self.timeline.pause();
        let Some((_, step)) = self.selected() else {
            return;
        };
        let id = step.id;
        // macOS presses the first button for Return, so that is the harmless one.
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Delete {id}?"),
            Some(
                "This removes its text, its recorded events and the images no other step uses \
                 from Demonstral's storage, and cannot be undone. It does not remove copies in \
                 backups, or traces that disk forensics could recover.",
            ),
            &[
                PromptButton::cancel("Cancel"),
                PromptButton::new("Delete step"),
            ],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(DELETE) {
                this.update_in(cx, |this, window, cx| this.delete(id, window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Takes the step off the screen at once, and removes it from storage in the background.
    /// If that fails, it is reported and tried again like any other unsaved change.
    fn delete(&mut self, id: StepId, window: &mut Window, cx: &mut Context<Self>) {
        let steps = self.session.workflow.steps();
        let Some(index) = steps.iter().position(|step| step.id == id) else {
            return;
        };
        let removal = self.session.delete_step(id);
        let last = self.session.workflow.steps().len().checked_sub(1);
        self.save_removal(removal, cx);
        // What was marked on its images goes with it.
        self.draft = None;
        self.annotating = None;
        self.text_edit = None;

        // The control that had the focus is about the deleted step.
        self.editor = None;
        match last {
            Some(last) => {
                self.select_index(index.min(last), cx);
                window.focus(&self.list_focus, cx);
            }
            None => {
                self.load_pictures(cx);
                window.focus(&self.goal.focus_handle(cx), cx);
            }
        }
        cx.notify();
    }

    /// Whether something was deleted or redacted here, but perhaps not in storage.
    pub fn is_removal_waiting(&self) -> bool {
        self.saver.is_removal_waiting()
    }

    /// The next undecided step after the selected one, starting again from the top.
    fn next_undecided(&self) -> Option<StepId> {
        let (index, _) = self.selected()?;
        let steps = self.session.workflow.steps();
        let (before, after) = steps.split_at(index);
        after[1..]
            .iter()
            .chain(before)
            .find(|step| step.decision() == Decision::NeedsReview)
            .map(|step| step.id)
    }

    /// Why the selected step cannot be marked as reviewed yet.
    fn obstacles(&self) -> Vec<String> {
        let Some((_, step)) = self.selected() else {
            return Vec::new();
        };
        let mut obstacles: Vec<_> = step.missing().iter().map(ToString::to_string).collect();
        if self.annotating.is_some() {
            obstacles.push("Choose Done to check the image as it will be exported.".into());
        } else if self.pictures.keys().any(|id| self.view(*id).is_none()) {
            obstacles.push("Wait until the images are loaded.".into());
        }
        let mut annotated = self.pictures.keys().filter_map(|id| self.annotations(*id));
        if annotated.any(|annotations| annotations.has_blank_label()) {
            obstacles.push("Write the text of every label on the images, or remove it.".into());
        }
        if self
            .screenshots()
            .iter()
            .any(|image| self.cuts_label(image))
        {
            obstacles.push("Make room for all of the text of every label on the images.".into());
        }
        if self.has_marked_areas() {
            obstacles.push("Apply or cancel the redaction.".into());
        }
        if self.timeline.is_playing() {
            // Otherwise the next step could take its place just before the click.
            obstacles.push("Pause the playback first.".into());
        }
        obstacles
    }

    /// The recorded events of a step, in the order they happened.
    fn events(&self, step: &Step) -> Vec<&Event> {
        let events = &self.session.journal.events;
        let find = |id| events.binary_search_by_key(id, |event| event.id).ok();
        let sources = step.source_events.iter();
        sources.filter_map(find).map(|at| &events[at]).collect()
    }

    /// The image from before the first event of a step, or from after its last.
    fn image(&self, step: &Step, side: Side) -> Option<Image> {
        let (before, after) = before_and_after(&self.events(step))?;
        Some(match side {
            Side::Before => before,
            Side::After => after,
        })
    }

    /// The captured images of the selected step.
    fn screenshots(&self) -> Vec<Screenshot> {
        self.selected()
            .into_iter()
            .flat_map(|(_, step)| [Side::Before, Side::After].map(|side| self.image(step, side)))
            .filter_map(|image| image?.screenshot().copied())
            .collect()
    }

    /// Loads the images of the selected step, and lets go of any others.
    fn load_pictures(&mut self, cx: &mut Context<Self>) {
        let needed = self.screenshots();
        let is_needed = |id: &AssetId| needed.iter().any(|screenshot| screenshot.asset == *id);
        for (_, picture) in self.pictures.extract_if(|id, _| !is_needed(id)) {
            drop_picture(picture, cx);
        }
        for screenshot in needed {
            let id = screenshot.asset;
            if self.pictures.contains_key(&id) {
                continue;
            }
            let assets = &self.session.journal.assets;
            let picture = match assets.binary_search_by_key(&id, |asset| asset.id) {
                Err(_) => Picture::Problem("it is not listed in this demonstration"),
                Ok(index) => {
                    let (store, session) = (self.store.clone(), self.session.id);
                    let asset = assets[index].clone();
                    let load = cx.background_spawn(async move {
                        let size = (screenshot.width, screenshot.height);
                        evidence::decode(store.read_image(session, &asset), size)
                    });
                    self.loading(id, load, cx)
                }
            };
            self.pictures.insert(id, picture);
        }
    }

    /// Shows an image as soon as it is there.
    fn loading(
        &self,
        id: AssetId,
        load: Task<Result<Arc<RenderImage>, &'static str>>,
        cx: &Context<Self>,
    ) -> Picture {
        Picture::Loading(cx.spawn(async move |this, cx| {
            let loaded = load.await;
            this.update(cx, |this, cx| {
                let picture = loaded.map_or_else(Picture::Problem, Picture::Shown);
                this.pictures.insert(id, picture);
                cx.notify();
            })
            .ok();
        }))
    }

    /// Where the keyboard goes on after a control in the evidence is gone.
    fn focus_evidence(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = if is_wide(window) {
            &self.evidence_focus
        } else {
            &self.list_focus
        };
        window.focus(focus, cx);
    }

    /// What the images and recorded details scroll with. In a small window, everything is in one
    /// column.
    fn evidence_view(&self) -> &ScrollHandle {
        if self.is_wide {
            &self.evidence_scroll
        } else {
            &self.details_scroll
        }
    }

    /// What everything scrolls with, if it is in one column.
    fn column(&self) -> Option<&ScrollHandle> {
        (!self.is_wide).then_some(&self.details_scroll)
    }

    /// Scrolls an area of an image into view. `image` is where that was drawn last.
    fn show_on_image(
        &self,
        image: Bounds<Pixels>,
        size: (f32, f32),
        rect: redaction::Rect,
        window: &mut Window,
    ) {
        if image.is_empty() {
            return;
        }
        let rect = rect.upright();
        let at = |x: f32, y: f32| {
            image.origin
                + point(
                    image.size.width * (x / size.0),
                    image.size.height * (y / size.1),
                )
        };
        let area = Bounds::from_corners(at(rect.left, rect.top), at(rect.right, rect.bottom));
        scrolling::show(self.evidence_view(), area, window);
    }
}

/// Whether the three panes fit side by side.
fn is_wide(window: &Window) -> bool {
    let viewport = window.viewport_size();
    viewport.width >= WIDE.0 && viewport.height >= WIDE.1
}

fn drop_picture(picture: Picture, cx: &mut App) {
    if let Picture::Shown(image) = picture {
        cx.drop_image(image, None);
    }
}

// What is on screen.
impl Review {
    fn undecided_summary(&self) -> String {
        let workflow = &self.session.workflow;
        let undecided: Vec<_> = workflow.undecided().map(|step| step.id).collect();
        if undecided.is_empty() {
            return "Every step is reviewed or excluded.".into();
        }
        let listed = undecided.iter().take(MOST_LISTED);
        let mut ids = listed.map(ToString::to_string).collect::<Vec<_>>();
        if undecided.len() > MOST_LISTED {
            ids.push(format!("and {} more", undecided.len() - MOST_LISTED));
        }
        format!(
            "{} of {} still need a decision: {}",
            undecided.len(),
            workflow.steps().len(),
            ids.join(", ")
        )
    }

    fn undecided(&self, cx: &Context<Self>) -> Div {
        let summary = self.undecided_summary();
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .child(
                div()
                    .debug_selector(|| "undecided".into())
                    .child(text!(id = "undecided", summary)),
            )
            .children(
                self.undo_buttons(cx)
                    .map(|buttons| follow("undo-part", self.column(), buttons)),
            )
            .children(self.next_undecided().map(|next| {
                let button = ui::secondary_button(
                    "next-undecided",
                    "Next undecided",
                    cx,
                    cx.listener(move |this, _, window, cx| {
                        this.select(next, cx);
                        // At the last one, this button goes.
                        if this.next_undecided().is_none() {
                            window.focus(&this.list_focus, cx);
                        }
                    }),
                );
                let button = button.debug_selector(|| "next-undecided".into());
                follow("next-part", self.column(), button)
            }))
    }

    /// What to call a step on one line, also if it has no instruction.
    fn heading(&self, step: &Step) -> SharedString {
        let heading = if step.needs_input() {
            let mut events = self.events(step).into_iter();
            evidence::text_entry(events.find(|event| matches!(event.action, Action::TextEntry(_))))
        } else {
            match step.heading() {
                "" => "No instruction".into(),
                heading => heading.into(),
            }
        };
        // Captured labels can contain line breaks.
        heading.replace(['\n', '\r'], " ").into()
    }

    fn list(&self, cx: &Context<Self>) -> Stateful<Div> {
        let count = self.session.workflow.steps().len();
        let link = theme::colors(cx).link;
        let rows = cx.processor(|this, range: Range<usize>, _, cx| {
            range.map(|index| this.row(index, cx)).collect::<Vec<_>>()
        });
        let index = |this: &Self| this.selected().map_or(0, |(index, _)| index);
        div()
            .id("steps")
            .role(Role::ListBox)
            .aria_label("Steps")
            .debug_selector(|| "steps".into())
            .key_context("StepList")
            .track_focus(&self.list_focus)
            // Always there, so that focus moves nothing.
            .border_2()
            .border_color(gpui::transparent_black())
            .rounded(px(TOKENS.radius.control))
            .focus(move |style| style.border_color(link))
            .on_action(cx.listener(move |this, _: &PreviousStep, _, cx| {
                this.select_index(index(this).saturating_sub(1), cx);
            }))
            .on_action(cx.listener(move |this, _: &NextStep, _, cx| {
                this.select_index(index(this) + 1, cx);
            }))
            .on_action(cx.listener(|this, _: &FirstStep, _, cx| this.select_index(0, cx)))
            .on_action(cx.listener(move |this, _: &LastStep, _, cx| {
                this.select_index(count.saturating_sub(1), cx);
            }))
            .on_action(cx.listener(|this, _: &MoveStepUp, window, cx| {
                this.move_selected(-1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveStepDown, window, cx| {
                this.move_selected(1, window, cx);
            }))
            .child(
                uniform_list("rows", count, rows)
                    .size_full()
                    .track_scroll(&self.list_scroll),
            )
    }

    fn row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let steps = self.session.workflow.steps();
        let step = &steps[index];
        let id = step.id;
        let is_selected = self.editor.as_ref().is_some_and(|editor| editor.step == id);
        let when = match self.events(step).first() {
            Some(event) => ui::format_moment(event.at_ms),
            None => "No evidence".into(),
        };
        let gate = step.authored().approval_gate.as_ref();
        div()
            .id(("step", index))
            .role(Role::ListBoxOption)
            .aria_label(format!(
                "{id}, {}, {}, {}",
                self.heading(step),
                structure::origin(step),
                decision_label(step.decision())
            ))
            .aria_selected(is_selected)
            .aria_position_in_set(index + 1)
            .aria_size_of_set(steps.len())
            .when(is_selected, |row| row.aria_active_descendant())
            .debug_selector(move || format!("step-{index}"))
            .w_full()
            .h(ROW_HEIGHT)
            .px(px(12.))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(4.))
            // Always there, so that selecting a step moves nothing.
            .border_2()
            .rounded(px(TOKENS.radius.control))
            .border_color(gpui::transparent_black())
            .when(is_selected, |row| {
                row.bg(colors.selected_background).border_color(colors.link)
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.select(id, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        mono(cx)
                            .text_color(colors.muted)
                            .child(text!(id = "id", id.to_string())),
                    )
                    .child(chip(step.decision())),
            )
            .child(
                div()
                    .truncate()
                    .when(is_selected, |title| title.font_weight(FontWeight::BOLD))
                    .child(text!(id = "heading", self.heading(step))),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(TOKENS.type_size.caption))
                    .text_color(colors.muted)
                    .child(text!(id = "origin", structure::origin(step))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        mono(cx)
                            .min_w_0()
                            .truncate()
                            .text_color(colors.muted)
                            .child(text!(
                                id = "when",
                                // Short enough to fit next to "Selected".
                                if gate.is_some() {
                                    format!("{when} · Gate")
                                } else {
                                    when
                                }
                            )),
                    )
                    .when(is_selected, |line| {
                        line.child(
                            div()
                                .flex_none()
                                .debug_selector(|| "selected-label".into())
                                .text_size(px(TOKENS.type_size.caption))
                                .font_weight(FontWeight::BOLD)
                                .child(text!(id = "selected", "Selected")),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The images and recorded facts of the selected step.
    fn evidence(&self, step: &Step, width: Pixels, cx: &Context<Self>) -> Vec<Part> {
        let colors = theme::colors(cx);
        let events = self.events(step);
        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(ui::heading(
                "evidence",
                2,
                format!("Evidence for {}", step.id),
            ));
        if events.is_empty() {
            return vec![
                (None, title.into_any_element()),
                (
                    None,
                    div()
                        .debug_selector(|| "human-authored".into())
                        .child(text!(
                            "Human-authored step. A person added it, and it has no captured \
                             evidence."
                        ))
                        .into_any_element(),
                ),
            ];
        }

        let is_side_by_side = !self.shows_large_images && width >= SIDE_BY_SIDE;
        let title = title.child(follow(
            "size-part",
            Some(self.evidence_view()),
            redaction::small(ui::secondary_button(
                "image-size",
                if self.shows_large_images {
                    "Smaller images"
                } else {
                    "Larger images"
                },
                cx,
                cx.listener(|this, _, _, cx| {
                    this.shows_large_images = !this.shows_large_images;
                    cx.notify();
                }),
            ))
            .debug_selector(|| "image-size".into()),
        ));
        let images = div()
            .flex()
            .when(!is_side_by_side, |images| images.flex_col())
            .gap(px(16.))
            .children([Side::Before, Side::After].into_iter().filter_map(|side| {
                // An image that is being redacted or annotated gets all the room.
                let draft = self.draft.as_ref().map(|draft| draft.side);
                let annotating = self.annotating.as_ref().map(|annotating| annotating.side);
                if draft.or(annotating).is_some_and(|shown| shown != side) {
                    return None;
                }
                let frame = self.frame(step, side, cx);
                Some(if is_side_by_side {
                    frame.flex_1().min_w_0()
                } else {
                    frame.w_full()
                })
            }));
        let has_several = events.len() > 1;
        let facts = events.into_iter().flat_map(|event| {
            // Says where the details of the next one begin.
            let id = has_several.then(|| evidence::Fact {
                name: EVENT,
                value: event.id.to_string(),
                is_trace_data: true,
                captured: None,
            });
            let facts = id.into_iter().chain(evidence::facts(event));
            facts.map(|fact| (event.id, fact))
        });
        let facts = div()
            .id("facts")
            .role(Role::List)
            .aria_label("Recorded details")
            .debug_selector(|| "facts".into())
            .flex()
            .flex_wrap()
            .gap_x(px(16.))
            .children(facts.enumerate().map(|(index, (event, fact))| {
                let view = Some(self.evidence_view());
                let redact = self.redact_text_button(event, &fact, cx);
                let redact = redact.map(|button| follow("redact-part", view, button));
                let form = self.text_form(event, &fact, cx);
                let form = form.map(|form| follow("form-part", view, form).into_any_element());
                div()
                    .id(("fact", index))
                    .role(Role::ListItem)
                    // Two columns where they fit, to keep all of it in view with the images.
                    .flex_basis(px(if is_side_by_side && form.is_none() {
                        200.
                    } else {
                        400.
                    }))
                    .flex_grow(1.)
                    // On a line of its own, so that the details of two events never share one.
                    .when(fact.name == EVENT, |row| row.flex_basis(relative(1.)))
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(12.))
                    .gap_y(px(8.))
                    .py(px(4.))
                    .border_t_1()
                    .border_color(colors.border)
                    .child(
                        div()
                            .flex_none()
                            .w(px(84.))
                            .text_color(colors.muted)
                            .child(text!(id = "name", fact.name)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(fact.is_trace_data, |value| {
                                value.font_family(TOKENS.font.mono.family.clone())
                            })
                            .child(text!(id = "value", fact.value)),
                    )
                    .children(redact)
                    .children(form)
            }));
        vec![
            (None, title.into_any_element()),
            (None, images.into_any_element()),
            (self.text_focus(cx), facts.into_any_element()),
        ]
    }

    /// One image with its caption, or why there is none.
    fn frame(&self, step: &Step, side: Side, cx: &Context<Self>) -> Div {
        let colors = theme::colors(cx);
        let name = side.name();
        let image = self.image(step, side);
        let draft = self.draft.as_ref();
        let annotating = self.annotating.as_ref();
        let can_change = image
            .as_ref()
            .and_then(Image::screenshot)
            .filter(|screenshot| {
                let picture = self.pictures.get(&screenshot.asset);
                !self.is_on_image() && matches!(picture, Some(Picture::Shown(_)))
            });
        let frame = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(follow(
                (name, 3_usize),
                Some(self.evidence_view()),
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::BOLD)
                            .child(text!(id = name, name)),
                    )
                    .children(can_change.map(|image| self.annotate_button(side, *image, cx)))
                    .children(can_change.map(|image| self.redact_button(side, *image, cx))),
            ))
            .children(draft.map(|draft| {
                let controls = self.redaction_controls(draft, cx);
                follow("redaction-part", Some(self.evidence_view()), controls)
            }))
            .children(annotating.map(|annotating| {
                let controls = self.annotation_controls(annotating, cx);
                follow("annotation-part", Some(self.evidence_view()), controls)
            }))
            .when(annotating.is_some(), |frame| {
                frame.on_action(cx.listener(|this, _: &workspace::Back, window, cx| {
                    this.stop_annotating(window, cx);
                }))
            })
            .when(draft.is_some(), |frame| {
                // Escape cancels this first, and only then leaves the screen.
                frame.on_action(cx.listener(|this, _: &workspace::Back, window, cx| {
                    this.cancel_redaction(cx);
                    this.focus_evidence(window, cx);
                }))
            });
        let placeholder = |message: String| {
            div()
                .p(px(16.))
                .border_1()
                .border_dashed()
                .border_color(colors.muted)
                .rounded(px(TOKENS.radius.control))
                .debug_selector(move || format!("no-image-{}", name.to_lowercase()))
                .child(text!(id = (name, 1_usize), message))
        };
        let Some(image) = &image else {
            let events = self.events(step);
            let event = match side {
                Side::Before => events.first(),
                Side::After => events.last(),
            };
            let why = event.and_then(|event| evidence::no_images(event));
            return frame.child(placeholder(why.unwrap_or("No image is recorded.").into()));
        };
        let screenshot = match image {
            Image::Captured(screenshot) | Image::DidNotSettle(screenshot) => screenshot,
            Image::Unavailable(reason) => {
                return frame.child(placeholder(format!("{name} image unavailable: {reason}.")));
            }
        };
        // Redacting is about all of the captured image, and annotating has to reach all of it.
        let is_whole = self.is_on_image();
        let annotations = self.annotations(screenshot.asset);
        let size = (screenshot.width, screenshot.height);
        let shown = match &annotations {
            Some(annotations) if !is_whole => {
                visible_area(size, annotations).map(|visible| screenshot.cropped(visible))
            }
            _ => Some(*screenshot),
        };
        let view = self.view(screenshot.asset);
        let (screenshot, picture) = match (shown, view) {
            (Some(shown), Some(Ok(picture))) => (shown, Some(picture)),
            (Some(shown), None) => (shown, None),
            (_, Some(Err(problem))) => {
                return frame.child(placeholder(format!(
                    "{name} image cannot be shown: {problem}."
                )));
            }
            (None, _) => {
                return frame.child(placeholder(format!(
                    "{name} image cannot be shown: nothing of it is inside its crop."
                )));
            }
        };

        // The target may be gone or elsewhere afterwards, so it is marked there only if that is
        // the only image there is.
        let has_before =
            matches!(self.image(step, Side::Before), Some(before) if before.screenshot().is_some());
        // It would cover what the user is working on.
        let marks = (!is_whole && (side == Side::Before || !has_before))
            .then(|| {
                // Of the event that the image belongs to.
                let events = self.events(step);
                let mut used = events
                    .iter()
                    .filter(|event| event.action.images().is_some());
                let event = match side {
                    Side::Before => used.find(|event| event.action.interaction().is_some()),
                    Side::After => used.next_back(),
                }?;
                evidence::marks(event, &screenshot)
            })
            .flatten()
            .unwrap_or_default();
        let (caption, time) = evidence::caption(image).unwrap_or_default();
        let assets = &self.session.journal.assets;
        let is_redacted = assets
            .binary_search_by_key(&screenshot.asset, |asset| asset.id)
            .is_ok_and(|index| assets[index].redacted);
        let redacted = if is_redacted {
            " Redacted: the solid black areas were covered by you."
        } else {
            ""
        };
        let annotated = match &annotations {
            Some(annotations) if draft.is_none() => annotation::summary(annotations),
            _ => String::new(),
        };
        let caption = SharedString::from(caption + &marks.caption + redacted + &annotated);
        let (width, height) = (screenshot.width as f32, screenshot.height as f32);
        // Never larger than it was on screen.
        let natural = px(width / screenshot.mapping.scale as f32);
        frame
            .child(
                div()
                    .w_full()
                    .max_w(natural)
                    .border_1()
                    .border_color(colors.muted)
                    .child(
                        div()
                            .id(name)
                            .role(Role::Image)
                            .aria_label(format!("{name} image. {caption}"))
                            .debug_selector(move || format!("image-{}", name.to_lowercase()))
                            .relative()
                            .w_full()
                            .aspect_ratio(width / height)
                            .children(picture.map(|picture| {
                                img(picture).size_full().object_fit(ObjectFit::Fill)
                            }))
                            .children(marks.target.map(|mark| highlight(mark, marks.point, cx)))
                            .when(marks.path.len() > 1, |image| {
                                image.child(drag_path(marks.path, marks.end, cx))
                            })
                            .children(draft.map(|draft| self.marked_areas(draft, cx)))
                            .children(
                                annotating.map(|annotating| self.annotation_layer(annotating, cx)),
                            ),
                    ),
            )
            .children(draft.map(|draft| self.redaction_status(draft)))
            .children(annotating.map(|annotating| self.annotation_status(annotating)))
            .child(
                div()
                    .id((name, 2_usize))
                    .role(Role::Label)
                    .aria_label(caption.clone())
                    .text_size(px(TOKENS.type_size.caption))
                    .text_color(colors.muted)
                    .child(
                        StyledText::new(caption)
                            // Splits the text there: GPUI changes the font of whole runs only.
                            .with_highlights([(time.clone(), HighlightStyle::default())])
                            .with_font_family_overrides([(
                                time,
                                TOKENS.font.mono.family.clone().into(),
                            )]),
                    ),
            )
    }

    fn goal(&self, cx: &Context<Self>) -> Part {
        let hint = Some("What should be true when the task is done.");
        field("Goal", hint, None, "field-goal", &self.goal, cx)
    }

    /// The fields of the selected step.
    fn fields(&self, step: &Step, cx: &Context<Self>) -> Vec<Part> {
        let Some(editor) = &self.editor else {
            return Vec::new();
        };
        let events = self.events(step);
        let is_own = is_own_instruction(&events, &step.authored().instruction);
        let show = |field_: Field| {
            let input = editor.input(field_);
            let mut origin = field_.origin(field_.read(step.authored()).is_empty());
            let mut hint = field_.hint();
            if field_ == Field::Instruction && is_own {
                origin = Some("Human-authored");
            }
            if field_ == Field::Instruction && step.is_text_entry() {
                origin = Some("Human-authored");
                hint = Some(
                    "Say what to enter here, without private values. What you typed was not \
                     recorded, but screenshots of other steps may show it.",
                );
            }
            field(field_.label(), hint, origin, field_.selector(), input, cx)
        };
        let heading = ui::heading("details", 2, format!("Edit {}", step.id));
        let mut parts = vec![(None, heading.into_any_element())];
        parts.extend([Field::Title, Field::Instruction].map(show));
        if step.is_text_entry() {
            parts.push(self.link_part(step, cx));
        }
        parts.extend([Field::Rationale, Field::Expected, Field::Observed].map(show));
        parts.extend(self.note_parts(cx));
        let has_gate = step.authored().approval_gate.is_some();
        parts.push((
            Some(self.gate_focus.clone()),
            self.gate_toggle(has_gate, cx),
        ));
        if has_gate {
            parts.extend([Field::GateName, Field::GateInstruction].map(show));
        }
        parts.push(self.structure(step, cx));
        parts.push((Some(self.deletion_focus.clone()), self.deletion(cx)));
        parts
    }

    fn deletion(&self, cx: &Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let delete = cx.listener(|this, _, window, cx| this.confirm_deletion(window, cx));
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .pt(px(16.))
            .border_t_1()
            .border_color(colors.border)
            .child(div().text_color(colors.muted).child(text!(
                "An excluded step stays on this Mac. To remove its recorded events and images for \
                 good, delete it."
            )))
            .child(
                ui::secondary_button("delete-step", "Delete step…", cx, delete)
                    .track_focus(&self.deletion_focus)
                    .debug_selector(|| "delete-step".into()),
            )
            .into_any_element()
    }

    fn gate_toggle(&self, is_on: bool, cx: &Context<Self>) -> AnyElement {
        const LABEL: &str = "Stop here for human approval";
        let toggle = cx.listener(|this: &mut Self, _, _, cx| this.toggle_gate(cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(checkbox("gate", LABEL, is_on, &self.gate_focus, cx, toggle))
            .child(div().text_color(theme::colors(cx).muted).child(text!(
                "An approval gate. The workflow describes actions; it never gives an agent \
                 permission to carry them out."
            )))
            .into_any_element()
    }

    /// Whether the step is reviewed or excluded, and the controls to change that.
    fn decision(&self, step: &Step, cx: &Context<Self>) -> Part {
        let colors = theme::colors(cx);
        let decision = step.decision();
        let obstacles = match decision {
            Decision::NeedsReview => self.obstacles(),
            _ => Vec::new(),
        };
        let can_review = obstacles.is_empty();
        let explanation = match decision {
            Decision::NeedsReview if can_review => {
                vec!["Check the text, the recorded details and both images first.".into()]
            }
            Decision::NeedsReview => obstacles,
            Decision::Reviewed => vec!["Any edit returns this step to Needs review.".into()],
            Decision::Excluded => vec!["This step is left out of the handoff.".into()],
        };
        let decide = |to| cx.listener(move |this: &mut Self, _, _, cx| this.decide(to, cx));
        // Each keeps its place and focus when what it does changes.
        let review = match decision {
            Decision::NeedsReview if can_review => Some(
                ui::primary_button("decide", "Mark reviewed", cx, decide(Decision::Reviewed))
                    .track_focus(&ui::reached(&self.decision_focus))
                    .debug_selector(|| "mark-reviewed".into()),
            ),
            Decision::NeedsReview => Some(
                ui::unavailable_button("decide", "Mark reviewed", cx)
                    .track_focus(&ui::passed_by(&self.decision_focus)),
            ),
            Decision::Reviewed => Some(
                ui::secondary_button("decide", "Undo review", cx, decide(Decision::NeedsReview))
                    .track_focus(&ui::reached(&self.decision_focus))
                    .debug_selector(|| "undo-review".into()),
            ),
            Decision::Excluded => None,
        };
        let (label, to, selector) = match decision {
            Decision::Excluded => ("Include again", Decision::NeedsReview, "include"),
            _ => ("Exclude step", Decision::Excluded, "exclude"),
        };
        let exclude = ui::secondary_button("exclude", label, cx, decide(to))
            .track_focus(&self.exclusion_focus)
            .debug_selector(move || selector.into());
        let element = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(ui::heading("decision", 2, "Decision"))
                    .child(chip(decision)),
            )
            .child(
                div()
                    .text_color(colors.muted)
                    .children(explanation.into_iter().enumerate().map(
                        |(index, line): (usize, String)| {
                            div().child(text!(id = ("explanation", index), line))
                        },
                    )),
            )
            .child(follow(
                "decision-part",
                self.column(),
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(12.))
                    .children(review)
                    .child(exclude),
            ));
        (
            Some(self.decision_focus.clone()),
            element.into_any_element(),
        )
    }

    /// When a control gets the focus, scrolls the part that holds it into view.
    fn follow_focus(&mut self, parts: &[Part], scroll: &ScrollHandle, window: &Window, cx: &App) {
        let focused = parts.iter().enumerate().find_map(|(index, (handle, _))| {
            let handle = handle
                .as_ref()
                .filter(|handle| handle.contains_focused(window, cx))?;
            Some((index, handle.clone()))
        });
        if let Some((index, handle)) = &focused
            && self.followed.as_ref() != Some(handle)
        {
            scroll.scroll_to_item(*index);
        }
        self.followed = focused.map(|(_, handle)| handle);
    }

    /// Nothing was recorded, but the goal can still be written down.
    fn empty(&self, width: Pixels, cx: &Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let scroll = &self.details_scroll;
        let screen = div()
            .id("empty")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            // Leaves room for focus rings.
            .p(px(8.))
            .debug_selector(|| "empty".into())
            .child(
                div()
                    .max_w(px(640.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(16.))
                    .child(ui::heading("steps", 2, "This recording has no steps"))
                    .child(div().text_color(colors.muted).child(text!(
                        id = "explanation",
                        format!(
                            "There is nothing to review or export, and a recording cannot be \
                             continued. To try again, make a new demonstration and click in the \
                             chosen window while the panel says Recording. {}",
                            recording_availability()
                        )
                    )))
                    .child(follow(
                        "new-part",
                        Some(scroll),
                        ui::primary_button("new", "New demonstration", cx, |_, window, cx| {
                            window.dispatch_action(Box::new(workspace::New), cx);
                        }),
                    ))
                    .child(div().w_full().child(follow(
                        "goal-part",
                        Some(scroll),
                        self.goal(cx).1,
                    ))),
            )
            .child(div().pt(px(24.)).child(follow(
                "timeline-part",
                Some(scroll),
                self.timeline(width, cx),
            )));
        scrolling::with_keys(screen, scroll).into_any_element()
    }
}

fn mono(_: &App) -> Div {
    div()
        .font_family(TOKENS.font.mono.family.clone())
        .text_size(px(TOKENS.type_size.caption))
}

fn decision_label(decision: Decision) -> &'static str {
    match decision {
        Decision::NeedsReview => "Needs review",
        Decision::Reviewed => "Reviewed",
        Decision::Excluded => "Excluded",
    }
}

fn checkbox(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    is_on: bool,
    focus: &FocusHandle,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let colors = theme::colors(cx);
    let ring = ui::focus_ring(cx);
    let (id, label) = (id.into(), label.into());
    let selector = id.to_string();
    div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
        .track_focus(focus)
        .debug_selector(move || selector)
        .flex()
        .items_center()
        .gap(px(8.))
        .py(px(4.))
        .rounded(px(TOKENS.radius.control))
        .cursor_pointer()
        .focus_visible(move |style| style.shadow(ring).bg(colors.surface))
        .on_click(on_click)
        .child(
            div()
                .flex_none()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(colors.muted)
                .rounded(px(TOKENS.radius.control))
                .when(is_on, |mark| {
                    mark.bg(colors.foreground)
                        .text_color(colors.background)
                        .child("✓")
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_weight(FontWeight::BOLD)
                .child(label),
        )
}

/// A decision as an icon and text, on its status colour.
fn chip(decision: Decision) -> Div {
    let status = theme::status_colors();
    let (icon, color) = match decision {
        Decision::NeedsReview => ("!", status.warning),
        Decision::Reviewed => ("✓", status.reviewed),
        Decision::Excluded => ("–", status.draft),
    };
    tag(icon, decision_label(decision), color)
}

/// A state as an icon and text, on its colour.
fn tag(icon: &'static str, label: &'static str, color: Rgba) -> Div {
    div()
        .flex_none()
        .flex()
        .gap(px(4.))
        .px(px(8.))
        .rounded(px(TOKENS.radius.control))
        .bg(color)
        .text_color(theme::on_status())
        .text_size(px(TOKENS.type_size.caption))
        .font_weight(FontWeight::BOLD)
        .child(icon)
        .child(text!(id = "state", label))
}

/// Says where a text comes from.
fn origin_tag(origin: &'static str, cx: &App) -> Div {
    div()
        .px(px(8.))
        .border_1()
        .border_color(theme::colors(cx).muted)
        .rounded(px(TOKENS.radius.control))
        .text_size(px(TOKENS.type_size.caption))
        .child(text!(id = "origin", origin))
}

fn field(
    label: impl Into<SharedString>,
    hint: Option<&'static str>,
    origin: Option<&'static str>,
    selector: impl Into<String>,
    input: &Entity<TextInput>,
    cx: &App,
) -> Part {
    let colors = theme::colors(cx);
    let (label, selector) = (label.into(), selector.into());
    let element = div()
        .id(label.clone())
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
                .children(origin.map(|origin| origin_tag(origin, cx))),
        )
        .children(hint.map(|hint| {
            div()
                .text_size(px(TOKENS.type_size.caption))
                .text_color(colors.muted)
                .child(text!(id = "hint", hint))
        }))
        .child(div().debug_selector(move || selector).child(input.clone()));
    let focus = input.read(cx).focus_handle(cx);
    (Some(focus), element.into_any_element())
}

/// Marks the target on an image that fills the parent element.
/// `point` names one that stands for an unknown control.
fn highlight(mark: Mark, point: &'static str, cx: &App) -> Div {
    let colors = theme::colors(cx);
    // Light and dark lines next to each other can be seen on any screenshot.
    let outline = |radius: Pixels| {
        div()
            .absolute()
            .border_1()
            .border_color(colors.background)
            .rounded(radius)
            .child(
                div()
                    .size_full()
                    .border_2()
                    .border_color(colors.link)
                    .rounded(radius)
                    .child(
                        div()
                            .size_full()
                            .border_1()
                            .border_color(colors.background)
                            .rounded(radius),
                    ),
            )
    };
    let label = |text: &'static str| {
        div()
            .absolute()
            .left(px(-4.))
            .px(px(4.))
            .bg(colors.link)
            .text_color(colors.background)
            .text_size(px(TOKENS.type_size.caption))
            .whitespace_nowrap()
            .child(text)
    };
    // Above the target, unless there is no room.
    let place = |label: Div, top: f32| {
        if top > 0.15 {
            label.bottom(relative(1.)).mb(px(4.))
        } else {
            label.top(relative(1.)).mt(px(4.))
        }
    };
    match mark {
        Mark::Area {
            left,
            top,
            width,
            height,
        } => div()
            .absolute()
            .left(relative(left))
            .top(relative(top))
            .w(relative(width))
            .h(relative(height))
            .debug_selector(|| "highlight".into())
            // Around the target, so that it covers nothing of it.
            .child(
                outline(px(2.))
                    .top(px(-4.))
                    .bottom(px(-4.))
                    .left(px(-4.))
                    .right(px(-4.)),
            )
            .child(place(label("Target"), top)),
        Mark::Point { left, top } => div()
            .absolute()
            .left(relative(left))
            .top(relative(top))
            .size(px(0.))
            .debug_selector(|| "highlight".into())
            .child(outline(px(12.)).top(px(-12.)).left(px(-12.)).size(px(24.)))
            .child(
                div()
                    .absolute()
                    .top(px(-12.))
                    .left(px(-12.))
                    .size(px(24.))
                    .child(place(label(point), top)),
            ),
    }
}

/// Draws the way of a drag on an image that fills the parent element: from a dot to a ring, which
/// is labelled `end`. What is outside the image is cut off.
fn drag_path(path: Vec<(f32, f32)>, end: &'static str, cx: &App) -> Div {
    let colors = theme::colors(cx);
    let (light, dark) = (colors.background, colors.link);
    let (first, last) = (path[0], path[path.len() - 1]);
    let line = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            // Both can be seen on any screenshot, as with the outline of a target.
            for (width, color) in [(px(6.), light), (px(3.), dark)] {
                let mut line = PathBuilder::stroke(width);
                for (index, (x, y)) in path.iter().enumerate() {
                    let at = bounds.origin + point(bounds.size.width * *x, bounds.size.height * *y);
                    if index == 0 {
                        line.move_to(at);
                    } else {
                        line.line_to(at);
                    }
                }
                if let Ok(line) = line.build() {
                    window.paint_path(line, color);
                }
            }
        },
    );
    let at = |(x, y): (f32, f32), selector: &'static str| {
        div()
            .absolute()
            .left(relative(x))
            .top(relative(y))
            .size(px(0.))
            .debug_selector(move || selector.into())
    };
    let round = |size: Pixels| {
        div()
            .absolute()
            .left(-size / 2.)
            .top(-size / 2.)
            .size(size)
            .rounded(size / 2.)
    };
    let label = div()
        .absolute()
        .px(px(4.))
        .bg(dark)
        .text_color(light)
        .text_size(px(TOKENS.type_size.caption))
        .whitespace_nowrap()
        .child(end);
    // On the side where there is room.
    let label = if last.0 > 0.8 {
        label.right(px(12.))
    } else {
        label.left(px(12.))
    };
    let label = if last.1 > 0.5 {
        label.bottom(px(4.))
    } else {
        label.top(px(4.))
    };
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(line.absolute().inset_0().size_full())
        .child(
            at(first, "drag-start").child(round(px(12.)).bg(dark).border_2().border_color(light)),
        )
        .child(
            at(last, "drag-end")
                .child(round(px(18.)).border_4().border_color(light))
                .child(round(px(16.)).border_2().border_color(dark))
                .child(label),
        )
}

/// A column that scrolls through its parts.
fn scroller(id: &'static str, scroll: &ScrollHandle, parts: Vec<Part>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(16.))
        // Leaves room for focus rings.
        .p(px(16.))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .children(
            parts
                .into_iter()
                .map(|(_, part)| div().flex_none().w_full().child(part)),
        )
}

impl Render for Review {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_annotation(window, cx);
        self.follow_area(window);
        self.draw_annotations(cx);
        let Some(step) = self.selected().map(|(_, step)| step.clone()) else {
            return self.empty(window.viewport_size().width - px(64.), cx);
        };
        if self.export.is_open() {
            return self.export_screen(window, cx);
        }
        let colors = theme::colors(cx);
        let viewport = window.viewport_size();
        let is_wide = is_wide(window);
        self.is_wide = is_wide;
        let (lead, message) = if self.draft.is_some() {
            (
                "! Redaction not applied.",
                "The stored image is unchanged. Apply or cancel the redaction before going to \
                 another step.",
            )
        } else {
            (
                "! Check for confidential information.",
                "Screenshots and labels can contain private details, including text you typed. \
                 Demonstral cannot find all sensitive information automatically.",
            )
        };
        let warning = div()
            .id("warning")
            .flex_none()
            .debug_selector(|| "warning".into())
            .flex()
            .flex_wrap()
            .gap_x(px(12.))
            .px(px(12.))
            .py(px(8.))
            .border_1()
            .border_color(theme::status_colors().warning)
            .rounded(px(TOKENS.radius.control))
            .bg(colors.surface)
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(text!(id = "lead", lead)),
            )
            // Wraps where it does not fit.
            .child(div().max_w_full().child(text!(id = "message", message)));
        let undecided = self.undecided(cx);

        if !is_wide {
            // Everything in one column, in the order it is used.
            let rows = self.session.workflow.steps().len().min(3);
            // With the border of the list.
            let height = ROW_HEIGHT * rows as f32 + px(4.);
            let mut parts = vec![(None, warning.into_any_element()), self.goal(cx)];
            parts.extend(self.details_parts(cx));
            parts.extend(self.input_parts(cx));
            parts.extend([
                (None, undecided.into_any_element()),
                (
                    Some(self.list_focus.clone()),
                    self.list(cx).h(height).into_any_element(),
                ),
            ]);
            parts.push(self.timeline_part(viewport.width - px(80.), cx));
            parts.extend(self.evidence(&step, viewport.width - px(96.), cx));
            parts.extend(self.fields(&step, cx));
            parts.push(self.decision(&step, cx));
            let scroll = self.details_scroll.clone();
            self.follow_focus(&parts, &scroll, window, cx);
            return scrolling::with_keys(scroller("review", &scroll, parts), &scroll)
                .size_full()
                .into_any_element();
        }

        let pane = || {
            div()
                .h_full()
                .flex()
                .flex_col()
                .bg(colors.surface)
                .border_1()
                .border_color(colors.border)
                .rounded(px(TOKENS.radius.panel))
                .overflow_hidden()
        };
        let list = pane()
            .flex_none()
            .w(LIST_WIDTH)
            .debug_selector(|| "pane-steps".into())
            .child(
                div()
                    .flex_none()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(ui::heading("steps-heading", 2, "Steps"))
                    .child(undecided),
            )
            .child(self.list(cx).flex_1().min_h_0().mx(px(4.)).mb(px(4.)));

        // What the panes on either side, their gaps and the window's margins leave.
        let width = viewport.width - LIST_WIDTH - DETAILS_WIDTH - px(2. * 12. + 2. * 24. + 32.);
        let evidence = self.evidence(&step, width, cx);
        let ring = ui::inner_focus_ring(cx);
        let evidence = pane()
            .flex_1()
            .min_w_0()
            .debug_selector(|| "pane-evidence".into())
            .child(scrolling::with_keys(
                scroller("evidence-pane", &self.evidence_scroll, evidence)
                    .flex_1()
                    .min_h_0()
                    // The ring follows the corners of the pane, inside its border.
                    .rounded(px(TOKENS.radius.panel - 1.))
                    .role(Role::Group)
                    .aria_label("Evidence")
                    .track_focus(&self.evidence_focus)
                    .focus(move |style| style.shadow(ring)),
                &self.evidence_scroll,
            ));

        let mut parts = vec![self.goal(cx)];
        parts.extend(self.details_parts(cx));
        parts.extend(self.input_parts(cx));
        parts.extend(self.fields(&step, cx));
        let scroll = self.details_scroll.clone();
        self.follow_focus(&parts, &scroll, window, cx);
        let details = pane()
            .flex_none()
            .w(DETAILS_WIDTH)
            .debug_selector(|| "pane-details".into())
            .child(
                scrolling::with_keys(scroller("details-pane", &scroll, parts), &scroll)
                    .flex_1()
                    .min_h_0(),
            )
            // Always in view, next to everything it is about.
            .child(
                div()
                    .flex_none()
                    .p(px(16.))
                    .border_t_1()
                    .border_color(colors.border)
                    .child(self.decision(&step, cx).1),
            );

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(warning)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(12.))
                    .child(list)
                    .child(evidence)
                    .child(details),
            )
            .child(self.timeline(viewport.width - px(48.), cx))
            .into_any_element()
    }
}

#[cfg(test)]
impl Review {
    pub fn saver(&self) -> &Arc<Saver> {
        &self.saver
    }

    /// The images of the selected step, by number.
    pub fn loaded_images(&self) -> Vec<u64> {
        let mut images: Vec<_> = self.pictures.keys().map(|id| id.0).collect();
        images.sort();
        images
    }
}
