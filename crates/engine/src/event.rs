//! Observed events.

use demonstral_model::{AssetId, EventId, literal};
use serde::{Deserialize, Serialize};

use crate::{Button, CutShort, Extent, Image, NoImage};

/// One observed interaction. Authored steps refer to it by ID. Changed only to redact it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: EventId,
    /// Monotonic time since the session started.
    pub at_ms: u64,
    pub action: Action,
    pub evidence: Vec<AssetId>,
    /// Captured texts that the user replaced or removed. What is there now, if anything, comes
    /// from a person, and the original is gone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub redacted: Vec<CapturedText>,
}

/// A text that was captured with an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CapturedText {
    App,
    WindowTitle,
    /// Of the target, or of a checkpoint.
    Label,
}

impl CapturedText {
    pub const ALL: [Self; 3] = [Self::App, Self::WindowTitle, Self::Label];
}

impl Event {
    /// `None` if it was not captured, or was removed.
    pub fn text(&self, which: CapturedText) -> Option<&str> {
        match (which, &self.action) {
            (CapturedText::App, action) => action.window()?.app.as_deref(),
            (CapturedText::WindowTitle, action) => action.window()?.title.as_deref(),
            (CapturedText::Label, Action::Checkpoint(checkpoint)) => checkpoint.label.as_deref(),
            (CapturedText::Label, action) => match action.target()? {
                Target::Accessibility { label, .. } => label.as_ref().map(|label| &*label.text),
                Target::Fallback { .. } => None,
            },
        }
    }

    /// Replaces a captured text by one from the user, or removes it. Does nothing if the event
    /// has no such text.
    pub fn redact_text(&mut self, which: CapturedText, replacement: Option<String>) {
        if self.text(which).is_none() {
            return;
        }
        let (window, target) = match &mut self.action {
            Action::Checkpoint(checkpoint) if which == CapturedText::Label => {
                checkpoint.label = replacement.clone();
                (None, None)
            }
            Action::Checkpoint(checkpoint) => (checkpoint.window.as_mut(), None),
            Action::Focus(focus) | Action::TextEntry(focus) => {
                (Some(&mut focus.window), Some(&mut focus.target))
            }
            Action::WindowChange(to) | Action::ScopeChange(to) => (Some(&mut to.window), None),
            action => action
                .interaction_mut()
                .map(|on| (&mut on.window, &mut on.target))
                .unzip(),
        };
        match (which, window, target) {
            (CapturedText::App, Some(window), _) => window.app = replacement,
            (CapturedText::WindowTitle, Some(window), _) => window.title = replacement,
            (CapturedText::Label, _, Some(Target::Accessibility { label, .. })) => {
                *label = replacement.map(|text| Label { text, source: None });
            }
            _ => {}
        }
        if !self.redacted.contains(&which) {
            self.redacted.push(which);
        }
    }

    /// Refers to another image wherever it refers to `old`. Returns whether it did.
    pub fn replace_asset(&mut self, old: AssetId, new: AssetId) -> bool {
        let mut has_changed = false;
        let mut replace = |asset: &mut AssetId| {
            if *asset == old {
                *asset = new;
                has_changed = true;
            }
        };
        self.evidence.iter_mut().for_each(&mut replace);
        let mut replace_in = |image: &mut Image| {
            if let Some(screenshot) = image.screenshot_mut() {
                replace(&mut screenshot.asset);
            }
        };
        if let Action::Checkpoint(checkpoint) = &mut self.action {
            replace_in(&mut checkpoint.image);
        } else if let Some(on) = self.action.interaction_mut() {
            replace_in(&mut on.before);
            replace_in(&mut on.after);
        }
        has_changed
    }

    /// Every asset it refers to. One can occur more than once.
    pub fn assets(&self) -> impl Iterator<Item = AssetId> {
        let images = self.action.images().into_iter();
        let shown = images.flat_map(|(before, after)| before.into_iter().chain([after]));
        self.evidence
            .iter()
            .copied()
            .chain(shown.filter_map(|image| Some(image.screenshot()?.asset)))
    }
}

/// The first image from before and the last from after, of events in the order they happened. The
/// two can be of different events. Passes over events that never have images, such as text entries.
/// `None` if there is nothing else. The one image of a checkpoint counts as from after.
pub fn before_and_after(events: &[&Event]) -> Option<(Image, Image)> {
    let shown = || events.iter().filter_map(|event| event.action.images());
    let (_, after) = shown().next_back()?;
    let before = shown().find_map(|(before, _)| before);
    Some((
        before.unwrap_or(Image::Unavailable(NoImage::Checkpoint)),
        after,
    ))
}

/// What a checkpoint without a label is called.
const CHECKPOINT: &str = "Checkpoint";

/// Whether the instruction of a step made only of checkpoints is in the user's own words: a label
/// they gave, or something they wrote since. False for the text that stands in for a label, also
/// if several such steps were combined, and for any other step.
pub fn is_own_instruction(events: &[&Event], instruction: &str) -> bool {
    let is_checkpoint = |event: &&Event| matches!(event.action, Action::Checkpoint(_));
    if events.is_empty() || !events.iter().all(is_checkpoint) {
        return false;
    }
    let has_label = events
        .iter()
        .any(|event| event.text(CapturedText::Label).is_some());
    has_label || instruction.split(". ").any(|part| part != CHECKPOINT)
}

/// What the user did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    /// The user marked this moment by hand.
    Checkpoint(Box<Checkpoint>),
    /// One press and release of the main mouse button, without dragging.
    Click(Box<Interaction>),
    /// Two of them in quick succession.
    DoubleClick(Box<Interaction>),
    /// One press and release of the right button, or of the main one with Control held.
    RightClick(Box<Interaction>),
    /// Scrolling without a longer break.
    Scroll(Box<Scroll>),
    /// The pointer moved while a button was held.
    Drag(Box<Drag>),
    /// The keyboard focus moved to a control, other than by clicking that control.
    Focus(Box<FocusedControl>),
    /// The keyboard focus came to an ordinary field that text can be entered in. Whether
    /// anything was entered, and what, is never observed.
    TextEntry(Box<FocusedControl>),
    /// The user went on in another selected window.
    WindowChange(Box<WindowUsed>),
    /// While recording was suspended, the user chose to have another window recorded too. Says
    /// nothing about what the window shows.
    ScopeChange(Box<WindowUsed>),
}

/// A moment that the user marked with the recorder panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    /// Written by the user, never captured.
    pub label: Option<String>,
    /// The selected window in use. `None` only if it was not recorded.
    #[serde(default)]
    pub window: Option<WindowContext>,
    /// What that window showed.
    #[serde(default = "no_image")]
    pub image: Image,
}

fn no_image() -> Image {
    Image::Unavailable(NoImage::NotSupported)
}

impl Default for Checkpoint {
    fn default() -> Self {
        Self {
            label: None,
            window: None,
            image: no_image(),
        }
    }
}

/// The window that the user went to, or added. Has no images, because nothing was done in it yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowUsed {
    pub window: WindowContext,
}

/// The control that got the keyboard focus. Has no images, because those could show what is then
/// typed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusedControl {
    pub window: WindowContext,
    pub target: Target,
}

/// Where the pointer was used, and what the window showed before and after.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Interaction {
    pub window: WindowContext,
    pub target: Target,
    pub before: Image,
    pub after: Image,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scroll {
    /// The target is what the pointer was over at the start.
    #[serde(flatten)]
    pub on: Interaction,
    /// When it was last scrolled. The event has the time of the start.
    pub end_ms: u64,
    pub extent: Extent,
    /// Set if it may have gone on.
    pub cut_short: Option<CutShort>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Drag {
    /// The target is what the button was pressed on.
    #[serde(flatten)]
    pub on: Interaction,
    pub button: Button,
    /// When the last point was reached. The event has the time of the press.
    pub end_ms: u64,
    /// From the start to the end, simplified to at most `MOST_PATH_POINTS`.
    pub path: Vec<Point>,
    /// Set if it went on. The last point is then not where it ended.
    pub cut_short: Option<CutShort>,
}

/// Where an interaction happened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowContext {
    /// `None` only if the user removed it.
    pub app: Option<String>,
    /// The title at that moment, if there was one.
    pub title: Option<String>,
    /// Tells the windows of a recording apart: 1 for the first that was selected, and so on.
    /// Recordings from before there could be several have only the first.
    #[serde(default = "first")]
    pub number: u32,
}

fn first() -> u32 {
    1
}

/// The control that was used, told apart by where the information comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "source",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Target {
    /// macOS Accessibility described the control.
    Accessibility {
        /// As macOS names it, such as `AXButton`.
        role: String,
        label: Option<Label>,
        /// Relative to the window.
        bounds: Option<Bounds>,
    },
    /// No control could be identified. This is evidence of where the click was, never a way
    /// to find the control again.
    Fallback {
        /// Relative to the window.
        at: Point,
        secure_field_check: SecureFieldCheck,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Label {
    pub text: String,
    /// `None` if the user replaced the captured label by this one.
    pub source: Option<LabelSource>,
}

/// The accessibility attribute that a label was read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LabelSource {
    Title,
    Description,
}

/// In points, from the top left of the window. It can lie outside, in a menu, sheet or dialog
/// that extends beyond the window.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// In points, from the top left of the window. It can lie outside, in a menu, sheet or dialog
/// that extends beyond the window.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Whether the click could have been in a secure field. A click that was known to be in one
/// is never recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SecureFieldCheck {
    /// The control exposes nothing that would tell.
    Unavailable,
}

/// A stretch of recording in which something may have been missed. It says nothing about
/// what that was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Incomplete {
    pub start_ms: u64,
    pub end_ms: u64,
    pub cause: IncompleteCause,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IncompleteCause {
    /// More happened at once than could be handled or saved.
    QueueFull,
    /// macOS stopped reporting mouse events for a while.
    ObserverStopped,
    /// It could not be established that an interaction was safe to record.
    CheckFailed,
    /// Recording paused or stopped before an interaction had been checked and accepted.
    NotInTime,
}

impl Action {
    /// The window it happened in, or that it is about.
    pub fn window(&self) -> Option<&WindowContext> {
        match self {
            Self::Checkpoint(checkpoint) => checkpoint.window.as_ref(),
            Self::Focus(focus) | Self::TextEntry(focus) => Some(&focus.window),
            Self::WindowChange(to) | Self::ScopeChange(to) => Some(&to.window),
            action => action.interaction().map(|on| &on.window),
        }
    }

    /// The control it was done to, if it was done to one.
    pub fn target(&self) -> Option<&Target> {
        match self {
            Self::Focus(focus) | Self::TextEntry(focus) => Some(&focus.target),
            action => action.interaction().map(|on| &on.target),
        }
    }

    /// The images from before and after. A checkpoint has only the second. `None` if this kind of
    /// action never has any.
    pub fn images(&self) -> Option<(Option<Image>, Image)> {
        match self {
            Self::Checkpoint(checkpoint) => Some((None, checkpoint.image)),
            action => action.interaction().map(|on| (Some(on.before), on.after)),
        }
    }

    /// What everything done with the pointer has in common. `None` for anything else.
    pub fn interaction(&self) -> Option<&Interaction> {
        match self {
            Self::Click(on) | Self::DoubleClick(on) | Self::RightClick(on) => Some(on),
            Self::Scroll(scroll) => Some(&scroll.on),
            Self::Drag(drag) => Some(&drag.on),
            Self::Checkpoint(_)
            | Self::Focus(_)
            | Self::TextEntry(_)
            | Self::WindowChange(_)
            | Self::ScopeChange(_) => None,
        }
    }

    fn interaction_mut(&mut self) -> Option<&mut Interaction> {
        match self {
            Self::Click(on) | Self::DoubleClick(on) | Self::RightClick(on) => Some(on),
            Self::Scroll(scroll) => Some(&mut scroll.on),
            Self::Drag(drag) => Some(&mut drag.on),
            Self::Checkpoint(_)
            | Self::Focus(_)
            | Self::TextEntry(_)
            | Self::WindowChange(_)
            | Self::ScopeChange(_) => None,
        }
    }

    /// When a scroll or drag ended. Everything else has only one time.
    pub fn end_ms(&self) -> Option<u64> {
        match self {
            Self::Scroll(scroll) => Some(scroll.end_ms),
            Self::Drag(drag) => Some(drag.end_ms),
            _ => None,
        }
    }

    /// Why the end of a scroll or drag is not known, if it is not.
    pub fn cut_short(&self) -> Option<CutShort> {
        match self {
            Self::Scroll(scroll) => scroll.cut_short,
            Self::Drag(drag) => drag.cut_short,
            _ => None,
        }
    }

    /// A first instruction for the step, made only of what was observed. `None` if only the user
    /// can say what to do. Braces in a label never refer to an input.
    pub fn instruction(&self) -> Option<String> {
        let instruction = match self {
            Self::Checkpoint(checkpoint) => match &checkpoint.label {
                Some(label) => label.clone(),
                None => CHECKPOINT.into(),
            },
            Self::Click(click) => format!("Click {}", click.target.describe()),
            Self::DoubleClick(on) => format!("Double-click {}", on.target.describe()),
            Self::RightClick(on) => format!("Right-click {}", on.target.describe()),
            Self::Scroll(scroll) => scroll.instruction(),
            Self::Drag(drag) => drag.instruction(),
            Self::Focus(focus) => format!("Move the focus to {}", focus.target.describe()),
            Self::TextEntry(_) => return None,
            Self::WindowChange(to) => format!("Switch to {}", to.window.describe()),
            Self::ScopeChange(to) => format!(
                "Nothing to do. From here on, {} was recorded too",
                to.window.describe()
            ),
        };
        Some(literal(&instruction))
    }
}

impl WindowContext {
    fn describe(&self) -> String {
        match &self.app {
            Some(app) => format!("“{app}” (window {} of the recording)", self.number),
            None => format!("window {} of the recording", self.number),
        }
    }
}

impl Scroll {
    fn instruction(&self) -> String {
        let how_far = match self.cut_short {
            None => self.extent.describe(),
            // It may have gone on.
            Some(_) => self
                .extent
                .directions()
                .first()
                .map(|(way, _)| (*way).into()),
        };
        let how_far = how_far.map(|how_far| format!(" {how_far}"));
        format!(
            "Scroll{} with the pointer over {}",
            how_far.unwrap_or_default(),
            self.on.target.describe()
        )
    }
}

impl Drag {
    /// From the start to the end, however it went in between. `None` if the end is not known.
    pub fn distance(&self) -> Option<Extent> {
        let (start, end) = (self.path.first()?, self.path.last()?);
        let distance = Extent::new(end.x - start.x, end.y - start.y);
        self.cut_short.is_none().then_some(distance)
    }

    fn instruction(&self) -> String {
        let with = match self.button {
            Button::Main => "",
            Button::Right => " with the right button",
        };
        let target = self.on.target.describe();
        let where_to = match self.distance() {
            Some(distance) => match distance.describe() {
                Some(distance) => format!(" {distance}"),
                None => " and back to where it began".into(),
            },
            None => " (where it ended was not recorded)".into(),
        };
        format!("Drag {target}{with}{where_to}")
    }
}

impl Target {
    fn describe(&self) -> String {
        match self {
            Self::Accessibility {
                role,
                label: Some(label),
                ..
            } => format!("“{}” ({})", label.text, role_name(role)),
            Self::Accessibility { role, .. } => {
                format!("an unlabelled control ({})", role_name(role))
            }
            Self::Fallback { .. } => "a control that could not be identified".into(),
        }
    }
}

/// `AXPopUpButton` as "pop up button".
pub fn role_name(role: &str) -> String {
    let mut name = String::new();
    for letter in role.strip_prefix("AX").unwrap_or(role).chars() {
        if letter.is_uppercase() && !name.is_empty() {
            name.push(' ');
        }
        name.extend(letter.to_lowercase());
    }
    name
}

/// Issues event IDs for one session, starting at 1 and never repeating.
#[derive(Debug, Default)]
pub struct EventSequence {
    last: u64,
}

impl EventSequence {
    pub fn next_id(&mut self) -> EventId {
        self.last += 1;
        EventId(self.last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NoImage;

    fn click(target: Target) -> Action {
        let none = Image::Unavailable(NoImage::NotSupported);
        Action::Click(Box::new(Interaction {
            window: WindowContext {
                app: Some("Fixture".into()),
                title: None,
                number: 1,
            },
            target,
            before: none,
            after: none,
        }))
    }

    #[test]
    fn fallback_evidence_is_stored_as_such() {
        let action = click(Target::Fallback {
            at: Point { x: 12.5, y: 40.0 },
            secure_field_check: SecureFieldCheck::Unavailable,
        });
        let json = serde_json::to_value(&action).unwrap();
        let expected = serde_json::json!({
            "kind": "click",
            "window": {"app": "Fixture", "title": null, "number": 1},
            "target": {
                "source": "fallback",
                "at": {"x": 12.5, "y": 40.0},
                "secureFieldCheck": "unavailable",
            },
            "before": {"unavailable": "notSupported"},
            "after": {"unavailable": "notSupported"},
        });
        assert_eq!(json, expected);
        assert_eq!(serde_json::from_value::<Action>(json).unwrap(), action);
    }

    #[test]
    fn instructions_never_invent_a_label() {
        let control = |label: Option<&str>| {
            click(Target::Accessibility {
                role: "AXPopUpButton".into(),
                label: label.map(|text| Label {
                    text: text.into(),
                    source: Some(LabelSource::Title),
                }),
                bounds: None,
            })
        };
        let instruction = |label| control(label).instruction().unwrap();
        assert_eq!(
            instruction(Some("Colour")),
            "Click “Colour” (pop up button)"
        );
        assert_eq!(
            instruction(None),
            "Click an unlabelled control (pop up button)"
        );
        assert_eq!(
            instruction(Some("{{baseUrl}}")),
            r"Click “\{{baseUrl}}” (pop up button)"
        );
        let label = Some("{{x}}".into());
        let checkpoint = Checkpoint {
            label,
            ..Checkpoint::default()
        };
        let checkpoint = Action::Checkpoint(Box::new(checkpoint)).instruction();
        assert_eq!(checkpoint.as_deref(), Some(r"\{{x}}"));
    }

    fn slider() -> Interaction {
        let target = Target::Accessibility {
            role: "AXSlider".into(),
            label: Some(Label {
                text: "Volume".into(),
                source: Some(LabelSource::Title),
            }),
            bounds: None,
        };
        let Action::Click(on) = click(target) else {
            unreachable!()
        };
        *on
    }

    #[test]
    fn scrolls_and_drags_are_stored_with_what_they_have_in_common_with_a_click() {
        let scroll = Action::Scroll(Box::new(Scroll {
            on: slider(),
            end_ms: 900,
            extent: Extent::new(0.0, 120.5),
            cut_short: None,
        }));
        let drag = Action::Drag(Box::new(Drag {
            on: slider(),
            button: Button::Main,
            end_ms: 700,
            path: vec![Point { x: 1.0, y: 2.0 }, Point { x: 41.0, y: 2.0 }],
            cut_short: Some(CutShort::LeftWindow),
        }));
        for (action, own) in [
            (
                &scroll,
                serde_json::json!({
                    "kind": "scroll",
                    "endMs": 900,
                    "extent": {"up": 0.0, "down": 120.5, "left": 0.0, "right": 0.0},
                    "cutShort": null,
                }),
            ),
            (
                &drag,
                serde_json::json!({
                    "kind": "drag",
                    "button": "main",
                    "endMs": 700,
                    "path": [{"x": 1.0, "y": 2.0}, {"x": 41.0, "y": 2.0}],
                    "cutShort": "leftWindow",
                }),
            ),
        ] {
            let mut expected = serde_json::to_value(slider()).unwrap();
            let expected_fields = expected.as_object_mut().unwrap();
            expected_fields.extend(own.as_object().unwrap().clone());
            let json = serde_json::to_value(action).unwrap();
            assert_eq!(json, expected);
            assert_eq!(&serde_json::from_value::<Action>(json).unwrap(), action);
        }
    }

    #[test]
    fn instructions_say_how_far_only_if_the_end_is_known() {
        let scroll = |down, cut_short| {
            Action::Scroll(Box::new(Scroll {
                on: slider(),
                end_ms: 900,
                extent: Extent::new(0.0, down),
                cut_short,
            }))
        };
        let drag = |x, cut_short| {
            Action::Drag(Box::new(Drag {
                on: slider(),
                button: Button::Main,
                end_ms: 700,
                path: [0.0, 90.0, x].map(|x| Point { x, y: 2.0 }).into(),
                cut_short,
            }))
        };
        let slider = "“Volume” (slider)";
        let broke_off = Some(CutShort::BrokeOff);
        for (action, expected) in [
            (
                Action::DoubleClick(Box::new(self::slider())),
                format!("Double-click {slider}"),
            ),
            (
                Action::RightClick(Box::new(self::slider())),
                format!("Right-click {slider}"),
            ),
            (
                scroll(120.0, None),
                format!("Scroll 120 points down with the pointer over {slider}"),
            ),
            (
                scroll(-120.0, broke_off),
                format!("Scroll up with the pointer over {slider}"),
            ),
            (drag(40.0, None), format!("Drag {slider} 40 points right")),
            (
                drag(0.0, None),
                format!("Drag {slider} and back to where it began"),
            ),
            (
                drag(40.0, broke_off),
                format!("Drag {slider} (where it ended was not recorded)"),
            ),
        ] {
            assert_eq!(action.instruction(), Some(expected));
        }
    }

    #[test]
    fn a_text_entry_says_where_and_has_no_room_for_what() {
        let field = FocusedControl {
            window: WindowContext {
                app: Some("Fixture".into()),
                title: Some("Fixture Controls".into()),
                number: 1,
            },
            target: Target::Accessibility {
                role: "AXTextField".into(),
                label: None,
                bounds: None,
            },
        };
        let focus = Action::Focus(Box::new(field.clone())).instruction();
        let expected = "Move the focus to an unlabelled control (text field)";
        assert_eq!(focus.as_deref(), Some(expected));
        let mut event = Event {
            id: EventId(1),
            at_ms: 5,
            action: Action::TextEntry(Box::new(field)),
            evidence: Vec::new(),
            redacted: Vec::new(),
        };
        assert_eq!(event.action.instruction(), None);
        assert_eq!(event.assets().count(), 0);
        let json = serde_json::to_value(&event.action).unwrap();
        let expected = serde_json::json!({
            "kind": "textEntry",
            "window": {"app": "Fixture", "title": "Fixture Controls", "number": 1},
            "target": {
                "source": "accessibility",
                "role": "AXTextField",
                "label": null,
                "bounds": null,
            },
        });
        assert_eq!(json, expected);
        event.redact_text(CapturedText::WindowTitle, None);
        assert_eq!(event.text(CapturedText::WindowTitle), None);
        assert_eq!(event.redacted, [CapturedText::WindowTitle]);
    }

    #[test]
    fn a_change_of_window_names_the_app_and_leaves_the_title_out() {
        let used = |number| {
            Box::new(WindowUsed {
                window: WindowContext {
                    app: Some("Preview".into()),
                    title: Some("Private title".into()),
                    number,
                },
            })
        };
        let mut event = Event {
            id: EventId(1),
            at_ms: 5,
            action: Action::WindowChange(used(2)),
            evidence: Vec::new(),
            redacted: Vec::new(),
        };
        let expected = "Switch to “Preview” (window 2 of the recording)";
        assert_eq!(event.action.instruction().as_deref(), Some(expected));
        let added = Action::ScopeChange(used(3)).instruction().unwrap();
        assert!(added.contains("window 3") && !added.contains("Private"));
        assert_eq!(event.text(CapturedText::Label), None);
        event.redact_text(CapturedText::WindowTitle, None);
        event.redact_text(CapturedText::App, None);
        let expected = serde_json::json!({
            "kind": "windowChange",
            "window": {"app": null, "title": null, "number": 2},
        });
        assert_eq!(serde_json::to_value(&event.action).unwrap(), expected);
        // From before windows were numbered.
        let old = serde_json::json!({"app": "Notes", "title": null});
        let old: WindowContext = serde_json::from_value(old).unwrap();
        assert_eq!(old.number, 1);
    }

    #[test]
    fn a_redacted_text_is_marked_and_its_original_is_gone() {
        let target = Target::Accessibility {
            role: "AXButton".into(),
            label: Some(Label {
                text: "Secret".into(),
                source: Some(LabelSource::Title),
            }),
            bounds: None,
        };
        let mut event = Event {
            id: EventId(1),
            at_ms: 5,
            action: click(target),
            evidence: Vec::new(),
            redacted: Vec::new(),
        };
        assert!(!serde_json::to_string(&event).unwrap().contains("redacted"));
        // It has no title, so there is nothing to mark.
        event.redact_text(CapturedText::WindowTitle, Some("Title".into()));
        event.redact_text(CapturedText::Label, Some("Submit".into()));
        event.redact_text(CapturedText::App, None);
        assert_eq!(event.redacted, [CapturedText::Label, CapturedText::App]);
        assert_eq!(event.text(CapturedText::App), None);
        let json = serde_json::to_value(&event).unwrap();
        let label = serde_json::json!({"text": "Submit", "source": null});
        assert_eq!(json["action"]["target"]["label"], label);
        assert_eq!(json["redacted"], serde_json::json!(["label", "app"]));
        assert_eq!(serde_json::from_value::<Event>(json).unwrap(), event);

        event.redact_text(CapturedText::Label, None);
        assert_eq!(event.text(CapturedText::Label), None);
        assert_eq!(event.redacted.len(), 2);
    }

    #[test]
    fn a_checkpoint_has_one_image_which_counts_as_from_after() {
        let old: Action = serde_json::from_str(r#"{"kind":"checkpoint","label":null}"#).unwrap();
        assert_eq!(old, Action::Checkpoint(Box::default()));

        let screenshot = |asset| {
            let point = crate::ScreenPoint { x: 0.0, y: 0.0 };
            Image::Captured(crate::Screenshot {
                asset: AssetId(asset),
                scope: crate::Scope::Window(7),
                taken_from_ms: 1,
                taken_until_ms: 2,
                width: 4,
                height: 2,
                mapping: crate::Mapping {
                    origin: point,
                    scale: 1.0,
                },
                window: Some(point),
            })
        };
        let event = |action| Event {
            id: EventId(1),
            at_ms: 5,
            action,
            evidence: Vec::new(),
            redacted: Vec::new(),
        };
        let mut on = slider();
        let window = on.window.clone();
        (on.before, on.after) = (screenshot(1), screenshot(2));
        let click = event(Action::Click(Box::new(on)));
        let mut checkpoint = event(Action::Checkpoint(Box::new(Checkpoint {
            label: Some("Price shown".into()),
            window: Some(window),
            image: screenshot(3),
        })));
        let none = Image::Unavailable(NoImage::Checkpoint);
        assert_eq!(
            before_and_after(&[&checkpoint]),
            Some((none, screenshot(3)))
        );
        // Whichever comes first, the image from before is that of the click.
        assert_eq!(
            before_and_after(&[&checkpoint, &click]),
            Some((screenshot(1), screenshot(2)))
        );
        assert_eq!(
            before_and_after(&[&click, &checkpoint]),
            Some((screenshot(1), screenshot(3)))
        );

        assert!(checkpoint.replace_asset(AssetId(3), AssetId(4)));
        assert_eq!(checkpoint.assets().collect::<Vec<_>>(), [AssetId(4)]);
        assert_eq!(checkpoint.text(CapturedText::App), Some("Fixture"));
        checkpoint.redact_text(CapturedText::App, None);
        assert_eq!(checkpoint.text(CapturedText::Label), Some("Price shown"));
        checkpoint.redact_text(CapturedText::Label, None);
        assert_eq!(checkpoint.text(CapturedText::Label), None);
        assert_eq!(checkpoint.text(CapturedText::App), None);
    }

    #[test]
    fn only_a_label_or_an_edit_makes_the_instruction_of_a_checkpoint_the_users_own() {
        let event = |action| Event {
            id: EventId(1),
            at_ms: 5,
            action,
            evidence: Vec::new(),
            redacted: Vec::new(),
        };
        let unlabelled = event(Action::Checkpoint(Box::default()));
        let labelled = event(Action::Checkpoint(Box::new(Checkpoint {
            label: Some("Price shown".into()),
            ..Checkpoint::default()
        })));
        let click = event(Action::Click(Box::new(slider())));
        let default = unlabelled.action.instruction().unwrap();
        assert!(!is_own_instruction(&[&unlabelled], &default));
        let combined = format!("{default}. {default}");
        assert!(!is_own_instruction(&[&unlabelled, &unlabelled], &combined));
        assert!(is_own_instruction(&[&unlabelled], "Check the price"));
        assert!(is_own_instruction(&[&labelled], "Price shown"));
        assert!(!is_own_instruction(&[&labelled, &click], "Price shown"));
        assert!(!is_own_instruction(&[], "Anything"));
    }

    #[test]
    fn event_ids_increase_from_one() {
        let mut sequence = EventSequence::default();
        let first = sequence.next_id();
        let second = sequence.next_id();
        assert_eq!(first.to_string(), "event-001");
        assert!(second > first);
    }
}
