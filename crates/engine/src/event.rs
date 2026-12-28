//! Observed events.

use demonstral_model::{AssetId, EventId, literal};
use serde::{Deserialize, Serialize};

use crate::Image;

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
        let (window, target) = match &self.action {
            Action::Checkpoint { label } => {
                return label.as_deref().filter(|_| which == CapturedText::Label);
            }
            Action::Click(click) => (&click.window, &click.target),
            Action::Focus(focus) | Action::TextEntry(focus) => (&focus.window, &focus.target),
        };
        match (which, target) {
            (CapturedText::App, _) => window.app.as_deref(),
            (CapturedText::WindowTitle, _) => window.title.as_deref(),
            (CapturedText::Label, Target::Accessibility { label, .. }) => {
                label.as_ref().map(|label| &*label.text)
            }
            (CapturedText::Label, Target::Fallback { .. }) => None,
        }
    }

    /// Replaces a captured text by one from the user, or removes it. Does nothing if the event
    /// has no such text.
    pub fn redact_text(&mut self, which: CapturedText, replacement: Option<String>) {
        if self.text(which).is_none() {
            return;
        }
        let place = match &mut self.action {
            Action::Checkpoint { label } => {
                *label = replacement;
                None
            }
            Action::Click(click) => Some((&mut click.window, &mut click.target, replacement)),
            Action::Focus(focus) | Action::TextEntry(focus) => {
                Some((&mut focus.window, &mut focus.target, replacement))
            }
        };
        if let Some((window, target, replacement)) = place {
            match (which, target) {
                (CapturedText::App, _) => window.app = replacement,
                (CapturedText::WindowTitle, _) => window.title = replacement,
                (CapturedText::Label, Target::Accessibility { label, .. }) => {
                    *label = replacement.map(|text| Label { text, source: None });
                }
                (CapturedText::Label, Target::Fallback { .. }) => {}
            }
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
        if let Action::Click(click) = &mut self.action {
            for image in [&mut click.before, &mut click.after] {
                if let Some(screenshot) = image.screenshot_mut() {
                    replace(&mut screenshot.asset);
                }
            }
        }
        has_changed
    }

    /// Every asset it refers to. One can occur more than once.
    pub fn assets(&self) -> impl Iterator<Item = AssetId> {
        let images = match &self.action {
            Action::Click(click) => Some([click.before, click.after]),
            Action::Checkpoint { .. } | Action::Focus(_) | Action::TextEntry(_) => None,
        };
        let shown = images.into_iter().flatten();
        self.evidence
            .iter()
            .copied()
            .chain(shown.filter_map(|image| Some(image.screenshot()?.asset)))
    }
}

/// The first image from before and the last from after, of events in the order they happened. The
/// two can be of different events. Passes over events that never have images, such as checkpoints and
/// text entries. `None` if there is nothing else.
pub fn before_and_after(events: &[&Event]) -> Option<(Image, Image)> {
    let mut clicks = events.iter().filter_map(|event| match &event.action {
        Action::Click(click) => Some(click),
        Action::Checkpoint { .. } | Action::Focus(_) | Action::TextEntry(_) => None,
    });
    let first = clicks.next()?;
    let last = clicks.next_back().unwrap_or(first);
    Some((first.before, last.after))
}

/// What the user did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    /// The user marked this moment by hand.
    Checkpoint { label: Option<String> },
    /// One press and release of the main mouse button, without dragging.
    Click(Box<Click>),
    /// The keyboard focus moved to a control, other than by clicking that control.
    Focus(Box<FocusedControl>),
    /// The keyboard focus came to an ordinary field that text can be entered in. Whether
    /// anything was entered, and what, is never observed.
    TextEntry(Box<FocusedControl>),
}

/// The control that got the keyboard focus. Has no images, because those could show what is then
/// typed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusedControl {
    pub window: WindowContext,
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Click {
    pub window: WindowContext,
    pub target: Target,
    pub before: Image,
    pub after: Image,
}

/// Where an interaction happened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowContext {
    /// `None` only if the user removed it.
    pub app: Option<String>,
    /// The title at that moment, if there was one.
    pub title: Option<String>,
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
    /// A first instruction for the step, made only of what was observed. `None` if only the user
    /// can say what to do. Braces in a label never refer to an input.
    pub fn instruction(&self) -> Option<String> {
        let instruction = match self {
            Self::Checkpoint { label: Some(label) } => label.clone(),
            Self::Checkpoint { label: None } => "Checkpoint".into(),
            Self::Click(click) => format!("Click {}", click.target.describe()),
            Self::Focus(focus) => format!("Move the focus to {}", focus.target.describe()),
            Self::TextEntry(_) => return None,
        };
        Some(literal(&instruction))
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
        Action::Click(Box::new(Click {
            window: WindowContext {
                app: Some("Fixture".into()),
                title: None,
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
            "window": {"app": "Fixture", "title": null},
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
        let checkpoint = Action::Checkpoint { label }.instruction();
        assert_eq!(checkpoint.as_deref(), Some(r"\{{x}}"));
    }

    #[test]
    fn a_text_entry_says_where_and_has_no_room_for_what() {
        let field = FocusedControl {
            window: WindowContext {
                app: Some("Fixture".into()),
                title: Some("Fixture Controls".into()),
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
            "window": {"app": "Fixture", "title": "Fixture Controls"},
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
    fn event_ids_increase_from_one() {
        let mut sequence = EventSequence::default();
        let first = sequence.next_id();
        let second = sequence.next_id();
        assert_eq!(first.to_string(), "event-001");
        assert!(second > first);
    }
}
