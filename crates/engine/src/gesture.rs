//! What sets scrolls, drags and the kinds of click apart: how far they went, and where.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{Action, Drag, Interaction, Point, ScreenPoint, Scroll};

/// How long nothing may be scrolled before a scroll has ended.
pub const SCROLL_ENDS: Duration = Duration::from_millis(500);
/// Most points in the path of a drag, with its start and end.
pub const MOST_PATH_POINTS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Button {
    Main,
    /// Also the main button while Control is held, which macOS treats the same.
    Right,
}

/// Why the end of a scroll or drag was not recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CutShort {
    /// Recording paused, was suspended or stopped first.
    BrokeOff,
    /// Input was missed while a scroll was going on, which may have been more of it.
    InputMissed,
    /// The pointer left the window.
    LeftWindow,
}

/// How far was scrolled in each direction, in points as macOS reports them. This is what was asked
/// for: the content can have reached its end before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Extent {
    /// Towards the top of the content.
    pub up: f64,
    pub down: f64,
    pub left: f64,
    pub right: f64,
}

impl Extent {
    /// From a distance to the right and down, either of which can be negative.
    pub fn new(right: f64, down: f64) -> Self {
        Self {
            up: (-down).max(0.0),
            down: down.max(0.0),
            left: (-right).max(0.0),
            right: right.max(0.0),
        }
    }

    pub fn add(&mut self, other: Self) {
        self.up += other.up;
        self.down += other.down;
        self.left += other.left;
        self.right += other.right;
    }

    /// The directions with at least a point, the longest first.
    pub fn directions(&self) -> Vec<(&'static str, f64)> {
        let mut directions = vec![
            ("down", self.down),
            ("up", self.up),
            ("right", self.right),
            ("left", self.left),
        ];
        directions.retain(|(_, points)| points.round() >= 1.0);
        directions.sort_by(|(_, a), (_, b)| b.total_cmp(a));
        directions
    }

    /// Such as "800 points down and 20 points up". `None` if it is less than a point.
    pub fn describe(&self) -> Option<String> {
        let parts = self.directions().into_iter().map(|(direction, points)| {
            let unit = if points.round() == 1.0 {
                "point"
            } else {
                "points"
            };
            format!("{points:.0} {unit} {direction}")
        });
        let mut parts: Vec<_> = parts.collect();
        let last = parts.pop()?;
        Some(if parts.is_empty() {
            last
        } else {
            format!("{} and {last}", parts.join(", "))
        })
    }
}

/// The way of a drag, simplified while it goes on, so that it never grows beyond
/// `MOST_PATH_POINTS`. Every point in it is one where the pointer was.
#[derive(Clone, Debug, PartialEq)]
pub struct Path(Vec<Point>);

impl Path {
    pub fn new(start: Point) -> Self {
        Self(vec![start])
    }

    pub fn push(&mut self, to: Point) {
        let points = &mut self.0;
        if points.len() > 1 && points.last() == Some(&to) {
            return;
        }
        points.push(to);
        // The one before it may turn out to be on a straight line.
        let index = points.len() - 2;
        if index > 0 && detour(points, index) < 0.01 {
            points.remove(index);
        }
        if points.len() > MOST_PATH_POINTS {
            let least = (1..points.len() - 1)
                .min_by(|a, b| detour(points, *a).total_cmp(&detour(points, *b)));
            points.remove(least.expect("there are points in between"));
        }
    }

    pub fn into_points(self) -> Vec<Point> {
        self.0
    }
}

/// How far a point is from the straight line between those before and after it.
fn detour(points: &[Point], index: usize) -> f64 {
    let (from, at, to) = (points[index - 1], points[index], points[index + 1]);
    let (x, y) = (to.x - from.x, to.y - from.y);
    let length = x * x + y * y;
    // Beyond either end if the pointer turned round there, and then it counts from that end.
    let along = if length > 0.0 {
        (((at.x - from.x) * x + (at.y - from.y) * y) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (at.x - from.x - along * x).hypot(at.y - from.y - along * y)
}

/// Where on screen a gesture may be followed: the recorded window, and the menu, sheet or dialog
/// tied to it in which the gesture began, both where they were at that moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub window: ScreenArea,
    pub began_in: ScreenArea,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenArea {
    pub origin: ScreenPoint,
    pub width: f64,
    pub height: f64,
}

impl ScreenArea {
    fn contains(&self, at: ScreenPoint) -> bool {
        let (x, y) = (at.x - self.origin.x, at.y - self.origin.y);
        x >= 0.0 && y >= 0.0 && x < self.width && y < self.height
    }
}

impl Place {
    /// Measured from the window's top left corner. `None` outside, which is not recorded.
    pub fn locate(&self, at: ScreenPoint) -> Option<Point> {
        let is_inside = self.window.contains(at) || self.began_in.contains(at);
        is_inside.then(|| self.relative(at))
    }

    pub fn relative(&self, at: ScreenPoint) -> Point {
        Point {
            x: at.x - self.window.origin.x,
            y: at.y - self.window.origin.y,
        }
    }
}

/// What was done with the pointer, once that is known.
#[derive(Clone, Debug, PartialEq)]
pub enum Gesture {
    Click,
    DoubleClick,
    RightClick,
    Scroll {
        end_ms: u64,
        extent: Extent,
        cut_short: Option<CutShort>,
    },
    Drag {
        button: Button,
        end_ms: u64,
        path: Vec<Point>,
        cut_short: Option<CutShort>,
    },
}

impl Gesture {
    pub fn into_action(self, on: Interaction) -> Action {
        match self {
            Self::Click => Action::Click(Box::new(on)),
            Self::DoubleClick => Action::DoubleClick(Box::new(on)),
            Self::RightClick => Action::RightClick(Box::new(on)),
            Self::Scroll {
                end_ms,
                extent,
                cut_short,
            } => Action::Scroll(Box::new(Scroll {
                on,
                end_ms,
                extent,
                cut_short,
            })),
            Self::Drag {
                button,
                end_ms,
                path,
                cut_short,
            } => Action::Drag(Box::new(Drag {
                on,
                button,
                end_ms,
                path,
                cut_short,
            })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn path(points: impl IntoIterator<Item = Point>) -> Vec<Point> {
        let mut points = points.into_iter();
        let mut path = Path::new(points.next().unwrap());
        points.for_each(|point| path.push(point));
        path.into_points()
    }

    #[test]
    fn a_straight_drag_is_its_start_and_end_and_a_turn_is_kept() {
        let straight = path((0..500).map(|n| at(f64::from(n), 2.0 * f64::from(n))));
        assert_eq!(straight, [at(0.0, 0.0), at(499.0, 998.0)]);
        // There and back again.
        let there = (0..=100).chain((50..100).rev());
        let back = path(there.map(|n| at(f64::from(n), 0.0)));
        assert_eq!(back, [at(0.0, 0.0), at(100.0, 0.0), at(50.0, 0.0)]);
        assert_eq!(path([at(1.0, 1.0), at(9.0, 1.0), at(1.0, 1.0)]).len(), 3);
    }

    #[test]
    fn a_long_winding_drag_keeps_its_ends_its_shape_and_at_most_64_points() {
        let circle = |n: u32| {
            let angle = f64::from(n) / 100.0;
            at(200.0 * angle.cos(), 200.0 * angle.sin())
        };
        // Four times round.
        let points = path((0..=2513).map(circle));
        assert!((32..=MOST_PATH_POINTS).contains(&points.len()));
        assert_eq!(points[0], circle(0));
        assert_eq!(*points.last().unwrap(), circle(2513));
        for side in [at(200.0, 0.0), at(-200.0, 0.0), at(0.0, 200.0)] {
            let near = |point: &Point| (point.x - side.x).hypot(point.y - side.y) < 60.0;
            assert!(points.iter().any(near), "{side:?}");
        }
    }

    #[test]
    fn an_extent_keeps_each_direction_and_names_the_longest_first() {
        let mut extent = Extent::new(0.0, 300.0);
        extent.add(Extent::new(-0.4, -20.0));
        extent.add(Extent::new(0.0, 500.0));
        assert_eq!(
            extent.describe().unwrap(),
            "800 points down and 20 points up"
        );
        assert_eq!(Extent::new(-1.0, 0.0).describe().unwrap(), "1 point left");
        assert_eq!(Extent::default().describe(), None);
    }

    #[test]
    fn only_the_window_and_what_it_began_in_can_be_located() {
        let area = |x, y, width, height| ScreenArea {
            origin: ScreenPoint { x, y },
            width,
            height,
        };
        let place = Place {
            window: area(-300.0, 50.0, 200.0, 100.0),
            began_in: area(-320.0, 140.0, 80.0, 60.0),
        };
        let locate = |x, y| place.locate(ScreenPoint { x, y });
        assert_eq!(locate(-290.0, 60.0), Some(at(10.0, 10.0)));
        // In a menu that extends beyond the window.
        assert_eq!(locate(-310.0, 190.0), Some(at(-10.0, 140.0)));
        assert_eq!(locate(-100.0, 60.0), None);
        assert_eq!(locate(-310.0, 60.0), None);
    }
}
