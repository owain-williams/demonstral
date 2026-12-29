//! Turns a reviewed session into the files of a bundle.

use std::{
    collections::{BTreeMap, HashMap},
    time::SystemTime,
};

use demonstral_engine::{
    self as engine, CapturedText, CutShort, LabelSource, NoImage, Point, SecureFieldCheck,
};
use demonstral_model::{
    self as model, Annotations, Area, AssetId, Decision, Mark, ParameterType, Spot,
};
use demonstral_storage::{Session, SessionId, SessionStore};
use serde::Serialize;

use crate::{
    Error, Moment, PreviewImage, Result, Source,
    contract::{
        self, Action, Annotation, BranchNote, Counts, Event, Evidence, FileEntry, GATE_RULE, Gate,
        Generator, Image, Incomplete, Manifest, NO_PERMISSION, Notices, Parameter, Pause, Pixel,
        PixelArea, Recording, Review, SCHEMA_VERSION, Screenshot, Statement, Step, Target, Text,
        Timing, UNTRUSTED, Workflow,
    },
    draw,
    files::{Files, sha256},
    markdown::{self, Alone, Section},
    screenshot_path, text_only,
};

const HUMAN: &str = "human-authored";
const REVIEWED: &str = "human-reviewed";
const CONFIRMED: &str = "human-confirmed";
const NOTICES: Notices = Notices {
    captured_text: UNTRUSTED,
    permission: NO_PERMISSION,
};
/// True of every bundle that this version writes.
const ALWAYS: [&str; 1] = [
    "Only clicks, scrolling and dragging with the main and right mouse buttons, changes of \
     window and keyboard focus, and places where text can be entered are recorded. What was typed is never \
     recorded. Other actions can be missing.",
];

/// Everything a bundle consists of but the images, which are only listed.
pub struct Built {
    pub workflow_id: SessionId,
    pub revision: u32,
    pub counts: Counts,
    /// `workflow.md`, in parts.
    pub guide: Vec<Section>,
    /// A text-only export, in parts.
    pub text: Vec<Section>,
    pub images: Vec<PreviewImage>,
    pub manifest: Vec<u8>,
    pub workflow: Vec<u8>,
    pub events: Vec<u8>,
    /// Every file but the manifest.
    pub files: Vec<FileEntry>,
}

pub fn write(
    store: &SessionStore,
    session: &Session,
    exported_at: SystemTime,
    mut files: Files,
) -> Result<Built> {
    let included: Vec<_> = session.workflow.included().collect();
    let mut pictures = Pictures {
        store,
        session,
        paths: HashMap::new(),
        images: BTreeMap::new(),
    };
    let mut steps = Vec::new();
    for (index, step) in included.iter().enumerate() {
        steps.push(self::step(step, index + 1, &mut pictures, &mut files)?);
    }
    let images: Vec<_> = pictures.images.into_values().collect();

    let excluded = session.workflow.steps().iter();
    let counts = Counts {
        steps: steps.len(),
        excluded_steps: excluded
            .filter(|step| step.decision() == Decision::Excluded)
            .count(),
        approval_gates: steps.iter().filter(|step| step.approval_required).count(),
        screenshots: images.len(),
        unresolved_items: session.workflow.unresolved_items(),
    };
    let goal = session.workflow.goal.clone().unwrap_or_default();
    let details = session.workflow.details();
    let workflow = Workflow {
        schema_version: SCHEMA_VERSION,
        id: session.id,
        revision: session.workflow.revision(),
        notices: NOTICES,
        goal: Statement {
            text: goal,
            source: HUMAN,
        },
        trigger: statement(&details.trigger, HUMAN),
        prerequisites: statements(&details.prerequisites),
        assumptions: statements(&details.assumptions),
        required_permissions: statements(&details.permissions),
        parameters: parameters(&details.parameters),
        excluded_steps: counts.excluded_steps,
        steps,
        success_criterion: statement(&details.success_criterion, HUMAN),
        manual_verification: statements(&details.verification),
        unresolved_questions: statements(&details.questions),
        known_limitations: statements(&details.limitations),
        limitations: limitations(session, &included, true),
    };
    let workflow_json = json(&workflow)?;
    files.add("workflow.json", &workflow_json)?;
    let guide = markdown::workflow(&workflow, &counts, None);
    files.add("workflow.md", markdown::join(&guide).as_bytes())?;
    let events = events(session, &included)?;
    files.add("events.jsonl", &events)?;

    let recording = recording(session, &workflow);
    let alone = Alone {
        recording: &recording,
        limitations: &limitations(session, &included, false),
    };
    let text = markdown::workflow(&workflow, &counts, Some(&alone));
    let text = text_only::seal(text, workflow.id);

    let manifest = Manifest {
        schema_version: SCHEMA_VERSION,
        format: contract::FORMAT,
        bundle_id: format!("{}-r{}", workflow.id, workflow.revision),
        workflow_id: workflow.id,
        workflow_revision: workflow.revision,
        exported_at: timestamp(exported_at),
        generator: Generator {
            name: "Demonstral",
            version: env!("CARGO_PKG_VERSION"),
        },
        notices: NOTICES,
        review: Review {
            every_step_reviewed: true,
            final_privacy_confirmation: true,
        },
        counts,
        recording,
        limitations: workflow.limitations,
        files: files.listed(),
    };
    let manifest_json = json(&manifest)?;
    files.add_unlisted("manifest.json", &manifest_json)?;
    Ok(Built {
        workflow_id: workflow.id,
        revision: workflow.revision,
        counts,
        guide,
        text,
        images,
        manifest: manifest_json,
        workflow: workflow_json,
        events,
        files: manifest.files,
    })
}

fn step(
    step: &model::Step,
    position: usize,
    pictures: &mut Pictures,
    files: &mut Files,
) -> Result<Step> {
    let mut events = Vec::new();
    for id in &step.source_events {
        let event = find_event(pictures.session, *id);
        events.push(event.ok_or(Error::MissingEvent(step.id, *id))?);
    }
    // What the user saw and reviewed: the first image and the last.
    let (first, last) = engine::before_and_after(&events).unzip();
    let shown = |image: Option<engine::Image>, event: Option<&&engine::Event>, moment| {
        event.map(|event| (image.ok_or(no_images(&event.action)), moment))
    };
    let before = shown(first, events.first(), Moment::Before);
    let after = shown(last, events.last(), Moment::After);
    let evidence = Evidence {
        before: pictures.image(step.id, before, files)?,
        after: pictures.image(step.id, after, files)?,
    };

    let mut limitations = Vec::new();
    if events.is_empty() {
        limitations.push(
            "Human-authored: a person added this step, and no evidence was captured for it.".into(),
        );
    }
    let is_fallback = |event: &&engine::Event| {
        let on = event.action.interaction();
        on.is_some_and(|on| matches!(on.target, engine::Target::Fallback { .. }))
    };
    if events.iter().any(is_fallback) {
        limitations.push(
            "The control could not be identified. The position is fallback evidence of where the \
             pointer was, not a way to find the control."
                .into(),
        );
        limitations.push(
            "Secure-field check unavailable: it is unknown whether this was a password field."
                .into(),
        );
    }
    let is_entry = |event: &&engine::Event| matches!(event.action, engine::Action::TextEntry(_));
    if events.iter().any(is_entry) {
        limitations.push(
            "What was typed was not recorded, and it is unknown whether anything was. A person \
             wrote what the instruction says about it."
                .into(),
        );
    }
    let was_cut_short = |why| {
        let mut events = events.iter();
        events.any(|event| event.action.cut_short() == Some(why))
    };
    if was_cut_short(CutShort::BrokeOff) {
        limitations.push(
            "Recording paused, was suspended or stopped during the scroll or drag, so it may have \
             gone on after what was recorded."
                .into(),
        );
    }
    if was_cut_short(CutShort::InputMissed) {
        limitations.push(
            "Some input was missed during the scroll, so it may have gone on after what was \
             recorded."
                .into(),
        );
    }
    if was_cut_short(CutShort::LeftWindow) {
        limitations.push(
            "The pointer left the area of the window during the drag. The rest of the drag, and \
             where it ended, were not recorded."
                .into(),
        );
    }
    if matches!(evidence.after, Image::DidNotSettle(_)) {
        limitations.push(
            "The window did not settle, so the image from after may not show the final result."
                .into(),
        );
    }

    let is_checkpoint =
        |event: &&engine::Event| matches!(event.action, engine::Action::Checkpoint(_));
    let authored = step.authored();
    let gate = authored.approval_gate.as_ref();
    Ok(Step {
        id: step.id,
        position,
        kind: if events.is_empty() { HUMAN } else { "recorded" },
        source_event_ids: step.source_events.clone(),
        title: statement(&authored.title, HUMAN),
        // It starts as a description of the event, and may still be that. That of a checkpoint is
        // the user's own label.
        instruction: Statement {
            text: authored.instruction.clone(),
            source: if step.is_text_entry() || events.iter().all(is_checkpoint) {
                HUMAN
            } else {
                REVIEWED
            },
        },
        rationale: statement(&authored.rationale, HUMAN),
        approval_required: gate.is_some(),
        approval_gate: gate.map(|gate| Gate {
            name: gate.name.clone(),
            instruction: gate.instruction.clone(),
            source: HUMAN,
            rule: GATE_RULE,
        }),
        actions: events.iter().map(|event| action(event)).collect(),
        timing: events.first().map(|first| Timing {
            start_ms: first.at_ms,
            end_ms: events
                .iter()
                .map(|event| event.action.end_ms().unwrap_or(event.at_ms))
                .fold(first.at_ms, u64::max),
        }),
        evidence,
        expected_outcome: statement(&authored.expected_outcome, HUMAN),
        observed_outcome: statement(&authored.observed_outcome, CONFIRMED),
        branch_notes: authored
            .branch_notes
            .iter()
            .map(|note| BranchNote {
                condition: note.condition.clone(),
                outcome: note.outcome.clone(),
                source: HUMAN,
                observed: false,
            })
            .collect(),
        limitations,
    })
}

fn find_event(session: &Session, id: model::EventId) -> Option<&engine::Event> {
    let events = &session.journal.events;
    let index = events.binary_search_by_key(&id, |event| event.id).ok()?;
    Some(&events[index])
}

fn statement(text: &Option<String>, source: &'static str) -> Option<Statement> {
    let text = text.clone()?;
    Some(Statement { text, source })
}

/// `None` if there are none, because that means the author did not specify any.
fn statements(texts: &[String]) -> Option<Vec<Statement>> {
    let statements = texts.iter().map(|text| Statement {
        text: text.clone(),
        source: HUMAN,
    });
    (!texts.is_empty()).then(|| statements.collect())
}

fn parameters(parameters: &[model::Parameter]) -> Option<Vec<Parameter>> {
    let human = |text: &String| Statement {
        text: text.clone(),
        source: HUMAN,
    };
    let exported = parameters.iter().map(|parameter| Parameter {
        name: parameter.name.clone(),
        reference: parameter.reference(),
        kind: contract::parameter_type(parameter.kind),
        required: parameter.is_required,
        description: human(&parameter.description),
        options: (parameter.kind == ParameterType::Choice).then(|| parameter.options.clone()),
        // Not even a draft shows one that is not confirmed.
        example: parameter.is_example_safe.then(|| human(&parameter.example)),
    });
    (!parameters.is_empty()).then(|| exported.collect())
}

/// A reason as it is called in the bundle, and in words.
type NoImages = (&'static str, &'static str);

/// Why a step has no images although it was recorded.
fn no_images(action: &engine::Action) -> NoImages {
    match action {
        engine::Action::Focus(_) => ("focus-change", "a change of focus has no images"),
        engine::Action::TextEntry(_) => ("text-entry", "it could show what was typed"),
        engine::Action::WindowChange(_) => ("window-change", "a change of window has no images"),
        engine::Action::ScopeChange(_) => ("scope-change", "adding a window has no images"),
        // The others have images, or their own reason why there are none.
        _ => ("not-recorded", "no image was recorded"),
    }
}

/// The screenshots that are in the bundle so far.
struct Pictures<'a> {
    store: &'a SessionStore,
    session: &'a Session,
    paths: HashMap<AssetId, String>,
    /// By path.
    images: BTreeMap<String, PreviewImage>,
}

impl Pictures<'_> {
    /// Adds an image to the bundle, unless it is there already. `None` stands for a step without
    /// events, and an error says why its kind of event never has images.
    fn image(
        &mut self,
        step: model::StepId,
        image: Option<(std::result::Result<engine::Image, NoImages>, Moment)>,
        files: &mut Files,
    ) -> Result<Image> {
        let unavailable = |reason, explanation: String| {
            Ok(Image::Unavailable {
                reason,
                explanation,
            })
        };
        let Some((image, moment)) = image else {
            return unavailable("not-recorded", "nothing was recorded for this step".into());
        };
        let image = match image {
            Ok(image) => image,
            Err((reason, explanation)) => return unavailable(reason, explanation.into()),
        };
        let (screenshot, describe): (_, fn(Screenshot) -> Image) = match &image {
            engine::Image::Captured(screenshot) => (screenshot, Image::Captured),
            engine::Image::DidNotSettle(screenshot) => (screenshot, Image::DidNotSettle),
            engine::Image::Unavailable(reason) => {
                return unavailable(contract::no_image(*reason), NoImage::to_string(reason));
            }
        };
        let failed = |error| Error::Image(step, moment, error);
        let assets = &self.session.journal.assets;
        let asset = assets
            .binary_search_by_key(&screenshot.asset, |asset| asset.id)
            .map(|index| &assets[index])
            .map_err(|_| {
                let problem = format!("{} is not listed", screenshot.asset);
                failed(demonstral_storage::Error::Damaged(problem))
            })?;
        let annotations = self.session.workflow.annotations(asset.id);
        let annotations = annotations.cloned().unwrap_or_default();
        let path = match self.paths.get(&asset.id) {
            Some(path) => path.clone(),
            None => {
                files.may_go_on()?;
                let source = Source {
                    asset: asset.clone(),
                    annotations: annotations.clone(),
                    scale: screenshot.mapping.scale,
                };
                let read = source.read(self.store, self.session.id);
                let (size, image) = read.map_err(failed)?;
                // Positions would be wrong, and it cannot be what was recorded.
                if size != (screenshot.width, screenshot.height) {
                    let problem = format!("{} does not have the recorded size", asset.id);
                    return Err(failed(demonstral_storage::Error::Damaged(problem)));
                }
                let png = image.encode()?;
                let path = files.add_shared(screenshot_path(step, moment), &png)?;
                let image = || PreviewImage {
                    path: path.clone(),
                    width: image.width,
                    height: image.height,
                    source,
                    sha256: sha256(&png),
                };
                self.images.entry(path.clone()).or_insert_with(image);
                self.paths.insert(asset.id, path.clone());
                path
            }
        };
        let size = (screenshot.width, screenshot.height);
        // There is no image otherwise.
        let visible = draw::visible_area(size, &annotations).ok_or_else(|| {
            let problem = format!("{} is cropped to nothing", asset.id);
            failed(demonstral_storage::Error::Damaged(problem))
        })?;
        let scale = screenshot.mapping.scale;
        let screenshot = screenshot.cropped(visible);
        let (x, y) = screenshot.pixel_at(Point { x: 0., y: 0. });
        Ok(describe(Screenshot {
            path,
            taken_from_ms: screenshot.taken_from_ms,
            taken_until_ms: screenshot.taken_until_ms,
            width: screenshot.width,
            height: screenshot.height,
            pixels_per_point: screenshot.mapping.scale,
            window_origin: Point { x, y },
            redacted: asset.redacted,
            cropped: (visible.width, visible.height) != size,
            annotations: described(&annotations, visible, scale),
        }))
    }
}

/// What is drawn on an image, in words and numbers. Leaves out what cannot be seen because it is
/// outside the visible part. A label never is.
fn described(annotations: &Annotations, visible: Area, scale: f64) -> Vec<Annotation> {
    let place = |area: Area| PixelArea {
        x: area.x - visible.x,
        y: area.y - visible.y,
        width: area.width,
        height: area.height,
    };
    let pixel = |at: Spot| Pixel {
        x: i64::from(at.x) - i64::from(visible.x),
        y: i64::from(at.y) - i64::from(visible.y),
    };
    let describe = |mark: &Mark| match mark {
        Mark::Highlight(area) => Some(Annotation::Highlight {
            area: place(area.within(&visible)?),
            source: HUMAN,
        }),
        Mark::Arrow { from, to } => {
            // One more, because a line straight across has no height.
            let around = Area {
                x: from.x.min(to.x),
                y: from.y.min(to.y),
                width: from.x.abs_diff(to.x).saturating_add(1),
                height: from.y.abs_diff(to.y).saturating_add(1),
            };
            around.within(&visible)?;
            Some(Annotation::Arrow {
                from: pixel(*from),
                to: pixel(*to),
                source: HUMAN,
            })
        }
        Mark::Label { text, .. } if text.trim().is_empty() => None,
        Mark::Label { at, text } => Some(Annotation::Label {
            text: text.clone(),
            area: place(draw::label_area(*at, text, visible, scale)),
            source: HUMAN,
        }),
    };
    annotations.marks.iter().filter_map(describe).collect()
}

/// Leaves out the window's title and everything else that is not part of the contract.
fn action(event: &engine::Event) -> Action {
    let app = || text(event, CapturedText::App, "system");
    let reference = |window: &engine::WindowContext| format!("window-{}", window.number);
    let target = match &event.action {
        engine::Action::Checkpoint(checkpoint) => {
            let label = event.text(CapturedText::Label).map(str::to_owned);
            let source = match &label {
                Some(_) => HUMAN,
                None if event.redacted.contains(&CapturedText::Label) => "removed",
                None => "unspecified",
            };
            return Action::Checkpoint {
                app: app(),
                window: checkpoint.window.as_ref().map(reference),
                label: Text {
                    text: label,
                    source,
                },
            };
        }
        engine::Action::WindowChange(to) => {
            return Action::WindowChange {
                app: app(),
                window: reference(&to.window),
            };
        }
        engine::Action::ScopeChange(added) => {
            return Action::ScopeChange {
                app: app(),
                window: reference(&added.window),
            };
        }
        engine::Action::Focus(focus) | engine::Action::TextEntry(focus) => &focus.target,
        engine::Action::Click(on)
        | engine::Action::DoubleClick(on)
        | engine::Action::RightClick(on) => &on.target,
        engine::Action::Scroll(scroll) => &scroll.on.target,
        engine::Action::Drag(drag) => &drag.on.target,
    };
    let target = match target {
        engine::Target::Accessibility {
            role,
            label,
            bounds,
        } => {
            let source = match label.as_ref().and_then(|label| label.source) {
                Some(LabelSource::Title) => "accessibility-title",
                Some(LabelSource::Description) => "accessibility-description",
                None => "human-provided",
            };
            Target::Accessibility {
                role: role.clone(),
                label: text(event, CapturedText::Label, source),
                bounds: *bounds,
            }
        }
        engine::Target::Fallback {
            at,
            secure_field_check: SecureFieldCheck::Unavailable,
        } => Target::FallbackPosition {
            position: *at,
            secure_field_check: "unavailable",
        },
    };
    let app = app();
    let window = event.action.window().map(reference).unwrap_or_default();
    let cut_short = event.action.cut_short().map(contract::cut_short);
    match &event.action {
        engine::Action::DoubleClick(_) => Action::DoubleClick {
            app,
            window,
            target,
        },
        engine::Action::RightClick(_) => Action::RightClick {
            app,
            window,
            target,
        },
        engine::Action::Scroll(scroll) => Action::Scroll {
            app,
            window,
            target,
            end_ms: scroll.end_ms,
            extent: scroll.extent,
            cut_short,
        },
        engine::Action::Drag(drag) => Action::Drag {
            app,
            window,
            target,
            button: contract::button(drag.button),
            end_ms: drag.end_ms,
            path: drag.path.clone(),
            cut_short,
        },
        engine::Action::Focus(_) => Action::FocusChange {
            app,
            window,
            target,
        },
        engine::Action::TextEntry(_) => Action::TextEntry {
            app,
            window,
            target,
            typed_text: "not-recorded",
        },
        engine::Action::Click(_)
        | engine::Action::Checkpoint(_)
        | engine::Action::WindowChange(_)
        | engine::Action::ScopeChange(_) => Action::Click {
            app,
            window,
            target,
        },
    }
}

/// `source` is where the text came from if the user has not changed it.
fn text(event: &engine::Event, which: CapturedText, source: &'static str) -> Text {
    let text = event.text(which).map(str::to_owned);
    let source = match (event.redacted.contains(&which), &text) {
        (true, Some(_)) => "human-provided",
        (true, None) => "removed",
        (false, Some(_)) => source,
        (false, None) => "unavailable",
    };
    Text { text, source }
}

/// The recorded events of the exported steps, in the order they happened.
fn events(session: &Session, included: &[&model::Step]) -> Result<Vec<u8>> {
    let mut lines = Vec::new();
    for event in &session.journal.events {
        let steps = included.iter();
        let step_ids: Vec<_> = steps
            .filter(|step| step.source_events.contains(&event.id))
            .map(|step| step.id)
            .collect();
        if step_ids.is_empty() {
            continue;
        }
        let line = Event {
            schema_version: SCHEMA_VERSION,
            id: event.id,
            step_ids,
            at_ms: event.at_ms,
            action: action(event),
        };
        serde_json::to_writer(&mut lines, &line).map_err(std::io::Error::from)?;
        lines.push(b'\n');
    }
    Ok(lines)
}

fn recording(session: &Session, workflow: &Workflow) -> Recording {
    let steps = workflow.steps.iter();
    let mut actions: Vec<_> = steps
        .flat_map(|step| step.source_event_ids.iter().zip(&step.actions))
        .collect();
    actions.sort_by_key(|(event, _)| **event);
    let mut apps = Vec::new();
    for (_, action) in actions {
        if let Some(app) = &action.app().text
            && !apps.contains(app)
        {
            apps.push(app.clone());
        }
    }
    let pauses = session.journal.gaps().into_iter().map(|gap| Pause {
        start_ms: gap.start_ms,
        end_ms: gap.end_ms,
        reason: contract::pause(gap.reason),
    });
    let incomplete = session.journal.incomplete.iter().map(|part| Incomplete {
        start_ms: part.start_ms,
        end_ms: part.end_ms,
        reason: contract::incomplete(part.cause),
    });
    Recording {
        platform: "macOS",
        apps,
        time_unit: "milliseconds",
        time_origin: "start of the recording",
        position_unit: "points",
        position_origin: "top left corner of the window",
        ended_unexpectedly: session.summary.interruption.is_some(),
        pauses: pauses.collect(),
        incomplete: incomplete.collect(),
    }
}

/// `has_manifest` is whether it is there to be referred to.
fn limitations(session: &Session, included: &[&model::Step], has_manifest: bool) -> Vec<String> {
    let listed = |under: &str| {
        if has_manifest {
            format!("The manifest lists when, under recording.{under}.")
        } else {
            "“Gaps in the recording” lists when.".into()
        }
    };
    let mut limitations: Vec<String> = ALWAYS.map(String::from).into();
    // All of them: a combined step can have events from before and after those of another.
    let recorded = included.iter().flat_map(|step| &step.source_events);
    if !recorded.is_sorted() {
        limitations.push(
            "A person changed the order of the steps, so it is not the order in which they were \
             recorded. The source events and times of each step show when it was recorded."
                .into(),
        );
    }
    if session.summary.interruption.is_some() {
        limitations
            .push("The recording ended unexpectedly, so the last actions can be missing.".into());
    }
    if !session.journal.incomplete.is_empty() {
        limitations.push(format!(
            "Some interactions can be missing. {}",
            listed("incomplete")
        ));
    }
    if !session.journal.gaps().is_empty() {
        limitations.push(format!(
            "Recording was paused or suspended. What happened then was not recorded. {}",
            listed("pauses")
        ));
    }
    limitations
}

/// To the second, in UTC.
fn timestamp(time: SystemTime) -> String {
    let since_epoch = time.duration_since(SystemTime::UNIX_EPOCH);
    let seconds = since_epoch.unwrap_or_default().as_secs();
    let seconds = i64::try_from(seconds).unwrap_or(i64::MAX);
    jiff::Timestamp::from_second(seconds)
        .unwrap_or(jiff::Timestamp::MAX)
        .to_string()
}

fn json(content: &impl Serialize) -> Result<Vec<u8>> {
    let mut json = serde_json::to_vec_pretty(content).map_err(std::io::Error::from)?;
    json.push(b'\n');
    Ok(json)
}
