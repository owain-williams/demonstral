//! Observed events.

use demonstral_model::{AssetId, EventId};
use serde::{Deserialize, Serialize};

use crate::{Image, Scope};

/// One observed interaction. Never edited; authored steps refer to it by ID.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: EventId,
    /// Monotonic time since the session started.
    pub at_ms: u64,
    pub action: Action,
    pub evidence: Vec<AssetId>,
}

/// What the user did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    /// The user marked this moment by hand.
    Checkpoint { label: Option<String> },
    /// One press and release of the main mouse button, without dragging.
    Click(Box<Click>),
    /// Another selected window became the active one.
    WindowChange { window: WindowContext },
    /// The user added a window to the recording. Nothing in it was observed before.
    ScopeChange { added: WindowContext },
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
    pub app: String,
    /// The title at that moment, if there was one.
    pub title: Option<String>,
}

/// One of the windows the user selected, at some moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedWindow {
    /// As the window server numbers it.
    pub id: u32,
    pub context: WindowContext,
}

impl SelectedWindow {
    pub fn scope(&self) -> Scope {
        Scope::Window(self.id)
    }
}

/// What was clicked, told apart by where the information comes from.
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
    pub source: LabelSource,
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
    /// Whether the user did this as part of the workflow. A change to the recording itself is
    /// kept, but is not a step.
    pub fn is_step(&self) -> bool {
        !matches!(self, Self::ScopeChange { .. })
    }

    /// A first instruction for the step, made only of what was observed.
    pub fn instruction(&self) -> String {
        match self {
            Self::Checkpoint { label: Some(label) } => label.clone(),
            Self::Checkpoint { label: None } => "Checkpoint".into(),
            Self::Click(click) => match &click.target {
                Target::Accessibility {
                    role,
                    label: Some(label),
                    ..
                } => format!("Click “{}” ({})", label.text, role_name(role)),
                Target::Accessibility { role, .. } => {
                    format!("Click an unlabelled control ({})", role_name(role))
                }
                Target::Fallback { .. } => "Click a control that could not be identified".into(),
            },
            // Without the title, which is only shown as evidence.
            Self::WindowChange { window } => format!("Switch to a window of {}", window.app),
            Self::ScopeChange { .. } => "Window added to the recording".into(),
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
                app: "Fixture".into(),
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
                    source: LabelSource::Title,
                }),
                bounds: None,
            })
        };
        assert_eq!(
            control(Some("Colour")).instruction(),
            "Click “Colour” (pop up button)"
        );
        assert_eq!(
            control(None).instruction(),
            "Click an unlabelled control (pop up button)"
        );
    }

    #[test]
    fn changes_of_window_and_scope_are_stored_and_only_the_first_is_a_step() {
        let window = WindowContext {
            app: "Fixture".into(),
            title: Some("Canvas".into()),
        };
        let stored = serde_json::json!({"app": "Fixture", "title": "Canvas"});
        let change = Action::WindowChange {
            window: window.clone(),
        };
        let added = Action::ScopeChange { added: window };
        for (action, expected, is_step) in [
            (
                &change,
                serde_json::json!({"kind": "windowChange", "window": stored}),
                true,
            ),
            (
                &added,
                serde_json::json!({"kind": "scopeChange", "added": stored}),
                false,
            ),
        ] {
            let json = serde_json::to_value(action).unwrap();
            assert_eq!(json, expected);
            assert_eq!(serde_json::from_value::<Action>(json).unwrap(), *action);
            assert_eq!(action.is_step(), is_step);
        }
        assert_eq!(change.instruction(), "Switch to a window of Fixture");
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
