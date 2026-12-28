//! Observed events.

use demonstral_model::{AssetId, EventId};
use serde::{Deserialize, Serialize};

use crate::Image;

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
    Checkpoint {
        label: Option<String>,
    },
    /// One press and release of the main mouse button, without dragging.
    Click(Box<Interaction>),
    /// Two clicks that macOS counts as one double-click. Its target and image from before are
    /// those of the first.
    DoubleClick(Box<Interaction>),
    /// The same as a click, with the secondary button or with Control held down.
    RightClick(Box<Interaction>),
    Scroll(Box<Scroll>),
    Drag(Box<Drag>),
}

/// What is recorded about everything that is done with the mouse.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Interaction {
    pub window: WindowContext,
    /// What was under the pointer when it began.
    pub target: Target,
    pub before: Image,
    pub after: Image,
}

/// Scrolling without a break. It began at the time of its event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scroll {
    #[serde(flatten)]
    pub interaction: Interaction,
    /// Where the pointer was when it began, relative to the window.
    pub at: Point,
    pub extent: Extent,
    /// The last input that was part of it.
    pub end_ms: u64,
    /// False if recording broke off before it was known to have ended.
    pub is_complete: bool,
}

/// How far the mouse or trackpad asked to scroll, in points, added up for each direction. What
/// was scrolled can have moved less, for example because it was at its end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extent {
    /// Towards the start of the content.
    pub up: u64,
    pub down: u64,
    pub left: u64,
    pub right: u64,
}

impl Extent {
    pub fn is_none(self) -> bool {
        self == Self::default()
    }

    /// Together with what was scrolled after this.
    pub fn and(self, more: Self) -> Self {
        Self {
            up: self.up.saturating_add(more.up),
            down: self.down.saturating_add(more.down),
            left: self.left.saturating_add(more.left),
            right: self.right.saturating_add(more.right),
        }
    }

    /// The directions scrolled in and how far, the furthest first.
    pub fn directions(self) -> Vec<(&'static str, u64)> {
        let mut directions = vec![
            ("down", self.down),
            ("up", self.up),
            ("right", self.right),
            ("left", self.left),
        ];
        directions.retain(|(_, distance)| *distance > 0);
        directions.sort_by_key(|(_, distance)| std::cmp::Reverse(*distance));
        directions
    }

    /// The directions that matter. Fingers on a trackpad always stray a little to the side.
    fn main_directions(self) -> String {
        let directions = self.directions();
        let furthest = directions.first().map_or(0, |(_, distance)| *distance);
        let names: Vec<_> = directions
            .iter()
            .filter(|(_, distance)| *distance >= furthest / 10)
            .map(|(name, _)| *name)
            .collect();
        names.join(" and ")
    }
}

/// The pointer was moved at least 4 points with a button held down. It began at the time of its
/// event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Drag {
    #[serde(flatten)]
    pub interaction: Interaction,
    pub button: Button,
    pub path: DragPath,
    /// When the button was released, or when recording broke off.
    pub end_ms: u64,
    /// False if recording broke off before the button was released. The path then ends where the
    /// pointer was last seen.
    pub is_complete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Button {
    Main,
    /// The right button, or the main one with Control held down.
    Secondary,
}

/// Where the pointer went, simplified. Relative to where the window was when the drag began,
/// even if the window itself is what was dragged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DragPath {
    pub start: Point,
    pub end: Point,
    /// What lies between them, in order.
    between: Vec<Point>,
}

impl DragPath {
    /// Most points kept, with the start and the end.
    pub const MOST_POINTS: usize = 64;

    pub fn new(start: Point, end: Point) -> Self {
        Self {
            start,
            end,
            between: Vec::new(),
        }
    }

    /// Moves the end. If there are too many points, leaves out the one that changes the shape
    /// the least.
    pub fn extend(&mut self, to: Point) {
        if to == self.end {
            return;
        }
        self.between.push(self.end);
        self.end = to;
        if self.between.len() + 2 <= Self::MOST_POINTS {
            return;
        }
        let points: Vec<_> = self.points().collect();
        let least = points
            .windows(3)
            .map(|near| detour(near[0], near[1], near[2]))
            .enumerate()
            .min_by(|(_, a), (_, b)| a.total_cmp(b));
        if let Some((index, _)) = least {
            self.between.remove(index);
        }
    }

    /// From the start to the end.
    pub fn points(&self) -> impl Iterator<Item = Point> {
        let between = self.between.iter().copied();
        std::iter::once(self.start)
            .chain(between)
            .chain(std::iter::once(self.end))
    }
}

/// How far `via` is from the straight line between its neighbours, which ends at both. So a
/// place where the pointer turned back counts, even if it did so along the same line.
fn detour(from: Point, via: Point, to: Point) -> f64 {
    let (x, y) = (to.x - from.x, to.y - from.y);
    let length = x * x + y * y;
    let along = if length > 0.0 {
        (((via.x - from.x) * x + (via.y - from.y) * y) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (via.x - from.x - along * x).hypot(via.y - from.y - along * y)
}

/// Where an interaction happened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowContext {
    pub app: String,
    /// The title at that moment, if there was one.
    pub title: Option<String>,
}

/// What an interaction was with, told apart by where the information comes from.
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
    /// No control could be identified. This is evidence of where the pointer was, never a way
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

/// Whether the interaction could have been with a secure field. One that was known to be is
/// never recorded.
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
    /// A first instruction for the step, made only of what was observed.
    pub fn instruction(&self) -> String {
        match self {
            Self::Checkpoint { label: Some(label) } => label.clone(),
            Self::Checkpoint { label: None } => "Checkpoint".into(),
            Self::Click(click) => format!("Click {}", click.target.name()),
            Self::DoubleClick(click) => format!("Double-click {}", click.target.name()),
            Self::RightClick(click) => format!("Right-click {}", click.target.name()),
            Self::Scroll(scroll) => format!(
                "Scroll {}, with the pointer on {}",
                scroll.extent.main_directions(),
                scroll.interaction.target.name()
            ),
            Self::Drag(drag) => {
                let button = match drag.button {
                    Button::Main => "",
                    Button::Secondary => " with the right mouse button",
                };
                format!("Drag from {}{button}", drag.interaction.target.name())
            }
        }
    }

    /// What it has in common with everything done with the mouse. `None` for a checkpoint.
    pub fn interaction(&self) -> Option<&Interaction> {
        match self {
            Self::Checkpoint { .. } => None,
            Self::Click(interaction)
            | Self::DoubleClick(interaction)
            | Self::RightClick(interaction) => Some(interaction),
            Self::Scroll(scroll) => Some(&scroll.interaction),
            Self::Drag(drag) => Some(&drag.interaction),
        }
    }
}

impl Target {
    /// What to call it in a sentence, made only of what was observed.
    fn name(&self) -> String {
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

    fn interaction() -> Interaction {
        let action = click(Target::Accessibility {
            role: "AXRow".into(),
            label: Some(Label {
                text: "Row 5".into(),
                source: LabelSource::Title,
            }),
            bounds: None,
        });
        action.interaction().unwrap().clone()
    }

    #[test]
    fn a_scroll_and_a_drag_are_stored_in_full() {
        let scroll = Action::Scroll(Box::new(Scroll {
            interaction: interaction(),
            at: Point { x: 5.0, y: 6.5 },
            extent: Extent {
                down: 300,
                up: 40,
                right: 3,
                left: 0,
            },
            end_ms: 900,
            is_complete: true,
        }));
        assert_eq!(
            scroll.instruction(),
            "Scroll down and up, with the pointer on “Row 5” (row)"
        );
        let mut path = DragPath::new(Point { x: 1.0, y: 2.0 }, Point { x: 5.0, y: 2.0 });
        path.extend(Point { x: 9.0, y: 7.0 });
        let drag = Action::Drag(Box::new(Drag {
            interaction: interaction(),
            button: Button::Main,
            path,
            end_ms: 900,
            is_complete: false,
        }));
        assert_eq!(drag.instruction(), "Drag from “Row 5” (row)");

        let json = serde_json::to_value(&drag).unwrap();
        assert_eq!(json["kind"], "drag");
        assert_eq!(json["target"]["role"], "AXRow");
        assert_eq!(json["path"]["start"]["x"], 1.0);
        assert_eq!(json["path"]["end"]["y"], 7.0);
        assert_eq!(json["isComplete"], false);
        for action in [scroll, drag] {
            let json = serde_json::to_string(&action).unwrap();
            assert_eq!(serde_json::from_str::<Action>(&json).unwrap(), action);
        }
    }

    #[test]
    fn a_long_path_keeps_its_ends_and_its_corners() {
        let corner = Point { x: 500.0, y: 0.0 };
        let mut path = DragPath::new(Point { x: 0.0, y: 0.0 }, Point { x: 5.0, y: 0.0 });
        for x in 2..=100 {
            path.extend(Point {
                x: f64::from(x) * 5.0,
                y: 0.0,
            });
        }
        for y in 1..=1000 {
            path.extend(Point {
                x: 500.0,
                y: f64::from(y),
            });
        }
        let points: Vec<_> = path.points().collect();
        assert_eq!(points.len(), DragPath::MOST_POINTS);
        assert_eq!(points[0], Point { x: 0.0, y: 0.0 });
        assert_eq!(
            points[63],
            Point {
                x: 500.0,
                y: 1000.0
            }
        );
        assert!(points.contains(&corner));
    }

    #[test]
    fn a_long_path_keeps_where_it_turned_back_along_the_same_line() {
        // Level, and at an angle.
        for slope in [0.0, 0.3] {
            let at = |x: i32| Point {
                x: f64::from(x),
                y: 40.0 + f64::from(x) * slope,
            };
            let mut path = DragPath::new(at(0), at(5));
            let out = (2..=100).map(|step| step * 5);
            let back = (0..100).rev().map(|step| step * 5);
            for x in out.chain(back) {
                path.extend(at(x));
            }
            let points: Vec<_> = path.points().collect();
            assert_eq!(points.len(), DragPath::MOST_POINTS);
            assert_eq!((points[0], points[63]), (at(0), at(0)));
            assert!(points.contains(&at(500)), "{points:?}");
        }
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
