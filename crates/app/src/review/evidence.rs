//! What was recorded for a step, in words and in pixels.

use std::{io, ops::Range, sync::Arc};

use demonstral_engine::{
    Action, Button, Event, Extent, Image, Interaction, LabelSource, NoImage, Point, Screenshot,
    SecureFieldCheck, Target, role_name,
};
use demonstral_storage::Error;
use gpui::RenderImage;
use image::{Frame, ImageFormat};

use crate::ui;

/// One thing that was observed.
#[derive(Debug, PartialEq)]
pub struct Fact {
    pub name: &'static str,
    pub value: String,
    /// A time or coordinates, which the brand sets in its monospaced font.
    pub is_trace_data: bool,
}

impl Fact {
    fn text(name: &'static str, value: impl Into<String>) -> Self {
        Self {
            name,
            value: value.into(),
            is_trace_data: false,
        }
    }

    fn trace_data(name: &'static str, value: String) -> Self {
        Self {
            name,
            value,
            is_trace_data: true,
        }
    }
}

/// What was observed. Images are described separately.
pub fn facts(event: &Event) -> Vec<Fact> {
    let time = |end_ms: Option<u64>| {
        let mut time = ui::format_moment(event.at_ms);
        if let Some(end_ms) = end_ms {
            time = format!("{time} to {}", ui::format_moment(end_ms));
        }
        Fact::trace_data("Recorded at", time)
    };
    let mut facts = match &event.action {
        Action::Checkpoint { label } => {
            let label = label.as_deref().unwrap_or("No label");
            return vec![
                Fact::text("Action", "Checkpoint"),
                time(None),
                Fact::text("Label", label),
            ];
        }
        Action::Click(_) => vec![Fact::text("Action", "Click"), time(None)],
        Action::DoubleClick(_) => vec![Fact::text("Action", "Double-click"), time(None)],
        Action::RightClick(_) => vec![Fact::text("Action", "Right-click"), time(None)],
        Action::Scroll(scroll) => vec![
            Fact::text("Action", "Scroll"),
            time(Some(scroll.end_ms)),
            Fact::trace_data("Extent", distances(scroll.extent)),
            Fact::text(
                "Note",
                "The extent is what the mouse or trackpad asked for. The content can have moved \
                 less.",
            ),
        ],
        Action::Drag(drag) => vec![
            Fact::text(
                "Action",
                match drag.button {
                    Button::Main => "Drag",
                    Button::Secondary => "Drag with the right mouse button",
                },
            ),
            time(Some(drag.end_ms)),
            Fact::trace_data("From", place(drag.path.start)),
            Fact::trace_data(
                if drag.is_complete { "To" } else { "Last seen" },
                place(drag.path.end),
            ),
            Fact::trace_data("Path", format!("{} points", drag.path.points().count())),
        ],
    };
    if is_incomplete(&event.action) {
        facts.push(Fact::text(
            "Incomplete",
            "Recording paused or stopped before this was over, or its end was missed. Only the \
             part before that is here.",
        ));
    }
    if let Some(interaction) = event.action.interaction() {
        facts.extend(surroundings(interaction));
    }
    facts
}

/// Whether only the beginning was recorded.
pub fn is_incomplete(action: &Action) -> bool {
    match action {
        Action::Scroll(scroll) => !scroll.is_complete,
        Action::Drag(drag) => !drag.is_complete,
        _ => false,
    }
}

fn place(at: Point) -> String {
    format!("Point {:.0}, {:.0} from the window's top left", at.x, at.y)
}

/// Such as "340 points down, 12 points right".
fn distances(extent: Extent) -> String {
    let directions = extent.directions().into_iter();
    let distances: Vec<_> = directions
        .map(|(direction, distance)| {
            let unit = if distance == 1 { "point" } else { "points" };
            format!("{distance} {unit} {direction}")
        })
        .collect();
    distances.join(", ")
}

/// The window and the target.
fn surroundings(interaction: &Interaction) -> Vec<Fact> {
    let title = interaction
        .window
        .title
        .as_deref()
        .unwrap_or("Untitled window");
    let mut facts = vec![
        Fact::text("App", &*interaction.window.app),
        Fact::text("Window", title),
    ];
    match &interaction.target {
        Target::Accessibility {
            role,
            label,
            bounds,
        } => {
            facts.push(Fact::text("Target", role_name(role)));
            facts.push(match label {
                Some(label) => {
                    let source = match label.source {
                        LabelSource::Title => "title",
                        LabelSource::Description => "description",
                    };
                    Fact::text("Label", format!("“{}” (from its {source})", label.text))
                }
                None => Fact::text("Label", "Not available"),
            });
            facts.push(match bounds {
                Some(bounds) => Fact::trace_data(
                    "Position",
                    format!(
                        "{:.0} × {:.0} points at {:.0}, {:.0} from the window's top left",
                        bounds.width, bounds.height, bounds.x, bounds.y
                    ),
                ),
                None => Fact::text("Position", "Not available, so the target is not outlined"),
            });
            facts.push(Fact::text("Source", "macOS Accessibility"));
        }
        Target::Fallback {
            at,
            secure_field_check: SecureFieldCheck::Unavailable,
        } => {
            facts.push(Fact::text("Target", "Could not be identified"));
            facts.push(Fact::trace_data("Position", place(*at)));
            facts.push(Fact::text(
                "Source",
                "Fallback evidence. The point shows where the pointer was, and does not \
                 identify the control.",
            ));
            facts.push(Fact::text(
                "Check",
                "Secure-field check unavailable. Make sure that this was not a password field.",
            ));
        }
    }
    facts
}

/// When a screenshot was taken, and whether it can be relied on. Also returns where in the text
/// the time is.
pub fn caption(image: &Image) -> Option<(String, Range<usize>)> {
    let (screenshot, warning) = match image {
        Image::Captured(screenshot) => (screenshot, ""),
        Image::DidNotSettle(screenshot) => (
            screenshot,
            " Did not settle: this may not be the final result.",
        ),
        Image::Unavailable(_) => return None,
    };
    let mut caption = String::from("Taken at ");
    let start = caption.len();
    caption.push_str(&ui::format_moment(screenshot.taken_until_ms));
    let time = start..caption.len();
    caption.push('.');
    caption.push_str(warning);
    Some((caption, time))
}

pub fn no_image(reason: NoImage) -> &'static str {
    match reason {
        NoImage::NotSupported => "this version of Demonstral could not take screenshots",
        NoImage::SystemTooOld => "screenshots of a single window need macOS 14.2 or later",
        NoImage::Failed => "macOS did not provide a screenshot",
        NoImage::Busy => "too many images were still being saved",
        NoImage::NotInTime => "none was taken close enough to it",
        NoImage::NextInteraction => "the window was used again first",
        NoImage::Paused => "recording paused or was suspended first",
        NoImage::Stopped => "recording stopped first",
    }
}

/// Something to show on an image. Places are fractions of its width and height, so that they fit
/// at any size the image is shown.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    /// The target.
    Area {
        left: f32,
        top: f32,
        width: f32,
        height: f32,
        /// Left out where another mark has one.
        has_label: bool,
    },
    /// Where the pointer was.
    Point { left: f32, top: f32, label: String },
    /// Where a drag went. Parts of it can be outside the image.
    Path {
        points: Vec<(f32, f32)>,
        end_label: &'static str,
    },
}

/// What to show of an action on an image, and a sentence about each. Leaves out what has no
/// known place in the image.
pub fn marks(action: &Action, screenshot: &Screenshot) -> Vec<(Mark, &'static str)> {
    let point = |at, label: String| {
        let (x, y) = screenshot.pixel_of(at)?;
        let (left, top) = fraction((x, y), screenshot);
        Some(Mark::Point { left, top, label })
    };
    let area = |target: &Target| match target {
        Target::Accessibility {
            bounds: Some(bounds),
            ..
        } => {
            let area = screenshot.area_of(*bounds)?;
            let (left, top) = fraction((area.x, area.y), screenshot);
            let (width, height) = fraction((area.width, area.height), screenshot);
            Some(Mark::Area {
                left,
                top,
                width,
                height,
                has_label: !matches!(action, Action::Drag(_)),
            })
        }
        _ => None,
    };
    let marks = match action {
        Action::Checkpoint { .. } => vec![],
        Action::Click(click) | Action::DoubleClick(click) | Action::RightClick(click) => {
            vec![match &click.target {
                Target::Fallback { at, .. } => (
                    point(*at, "Click point".into()),
                    "Marked: the point that was clicked.",
                ),
                target => (area(target), "Outlined: the target of the click."),
            }]
        }
        Action::Scroll(scroll) => vec![(
            point(scroll.at, scrolled(scroll.extent)),
            "Marked: where the pointer was, and how far it scrolled in which direction.",
        )],
        Action::Drag(drag) => {
            let places = drag.path.points().map(|at| screenshot.pixel_at(at));
            let path = Mark::Path {
                points: places.map(|at| fraction(at, screenshot)).collect(),
                end_label: if drag.is_complete {
                    "Drag end"
                } else {
                    "Last seen"
                },
            };
            vec![
                (
                    area(&drag.interaction.target),
                    "Outlined: what the drag began on.",
                ),
                (
                    point(drag.path.start, "Drag start".into()),
                    "Line: the path of the pointer.",
                ),
                (
                    Some(path),
                    if drag
                        .path
                        .points()
                        .all(|at| screenshot.pixel_of(at).is_some())
                    {
                        ""
                    } else {
                        "Part of the path is outside the image."
                    },
                ),
            ]
        }
    };
    let marks = marks.into_iter();
    marks
        .filter_map(|(mark, about)| Some((mark?, about)))
        .collect()
}

/// A place in an image, from pixels to fractions of its size.
fn fraction((x, y): (f64, f64), screenshot: &Screenshot) -> (f32, f32) {
    (
        (x / f64::from(screenshot.width)) as f32,
        (y / f64::from(screenshot.height)) as f32,
    )
}

/// Such as "Scroll ↓ 340 down". Without a direction that hardly counts next to the first.
fn scrolled(extent: Extent) -> String {
    let directions = extent.directions();
    let furthest = directions.first().map_or(0, |(_, distance)| *distance);
    let parts: Vec<_> = directions
        .into_iter()
        .filter(|(_, distance)| *distance >= furthest / 10)
        .map(|(direction, distance)| {
            let arrow = match direction {
                "up" => "↑",
                "down" => "↓",
                "left" => "←",
                _ => "→",
            };
            format!("{arrow} {distance} {direction}")
        })
        .collect();
    format!("Scroll {}", parts.join(", "))
}

/// Decodes a saved image for display. The error completes "The image cannot be shown: …".
/// Can take a while.
pub fn decode(
    file: Result<Vec<u8>, Error>,
    screenshot: &Screenshot,
) -> Result<Arc<RenderImage>, &'static str> {
    let file = file.map_err(|error| match error {
        Error::Io(_, error) if error.kind() == io::ErrorKind::NotFound => {
            "its file is missing from this demonstration"
        }
        _ => "its file could not be read",
    })?;
    let mut pixels = image::load_from_memory_with_format(&file, ImageFormat::Png)
        .map_err(|_| "its file is damaged")?
        .into_rgba8();
    // Otherwise the target would be marked in the wrong place.
    if pixels.dimensions() != (screenshot.width, screenshot.height) {
        return Err("its file does not have the size that was recorded");
    }
    // GPUI wants BGRA.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

#[cfg(test)]
mod tests {
    use demonstral_engine::{
        Bounds, Drag, DragPath, Label, Mapping, Scope, ScreenPoint, Scroll, WindowContext,
    };
    use demonstral_model::{AssetId, EventId};

    use super::*;

    fn event(target: Target) -> Event {
        let none = Image::Unavailable(NoImage::NotInTime);
        Event {
            id: EventId(1),
            at_ms: 4210,
            action: Action::Click(Box::new(Interaction {
                window: WindowContext {
                    app: "Fixture".into(),
                    title: Some("Fixture Controls".into()),
                },
                target,
                before: none,
                after: none,
            })),
            evidence: Vec::new(),
        }
    }

    fn screenshot(width: u32, height: u32) -> Screenshot {
        Screenshot {
            asset: AssetId(1),
            scope: Scope::Window(1),
            taken_from_ms: 3900,
            taken_until_ms: 4000,
            width,
            height,
            mapping: Mapping {
                origin: ScreenPoint { x: -1440., y: 25. },
                scale: 2.,
            },
            window: Some(ScreenPoint { x: -1440., y: 25. }),
        }
    }

    #[test]
    fn a_labelled_control_is_described_with_its_source() {
        let facts = facts(&event(Target::Accessibility {
            role: "AXButton".into(),
            label: Some(Label {
                text: "Approve".into(),
                source: LabelSource::Title,
            }),
            bounds: None,
        }));
        let expected = [
            ("Action", "Click"),
            ("Recorded at", "0:04.2"),
            ("App", "Fixture"),
            ("Window", "Fixture Controls"),
            ("Target", "button"),
            ("Label", "“Approve” (from its title)"),
            ("Position", "Not available, so the target is not outlined"),
            ("Source", "macOS Accessibility"),
        ];
        let facts: Vec<_> = facts.iter().map(|fact| (fact.name, &*fact.value)).collect();
        assert_eq!(facts, expected);
    }

    #[test]
    fn times_and_coordinates_are_trace_data_and_words_are_not() {
        let trace_data = |target| -> Vec<_> {
            let facts = facts(&event(target)).into_iter();
            let trace_data = facts.filter(|fact| fact.is_trace_data);
            trace_data.map(|fact| (fact.name, fact.value)).collect()
        };
        let control = |bounds| Target::Accessibility {
            role: "AXButton".into(),
            label: None,
            bounds,
        };
        let bounds = Bounds {
            x: 60.,
            y: 120.,
            width: 80.,
            height: 32.,
        };
        let time = ("Recorded at", "0:04.2".to_string());
        let position = |text: &str| ("Position", text.to_string());
        assert_eq!(
            trace_data(control(Some(bounds))),
            [
                time.clone(),
                position("80 × 32 points at 60, 120 from the window's top left")
            ]
        );
        assert_eq!(trace_data(control(None)), std::slice::from_ref(&time));
        let fallback = Target::Fallback {
            at: Point { x: 12., y: 40. },
            secure_field_check: SecureFieldCheck::Unavailable,
        };
        assert_eq!(
            trace_data(fallback),
            [time, position("Point 12, 40 from the window's top left")]
        );
    }

    #[test]
    fn a_caption_says_where_its_time_is() {
        let shot = screenshot(4, 2);
        let (text, time) = caption(&Image::Captured(shot)).unwrap();
        assert_eq!((&*text, &text[time]), ("Taken at 0:04.0.", "0:04.0"));
        let (text, time) = caption(&Image::DidNotSettle(shot)).unwrap();
        assert!(text.starts_with("Taken at 0:04.0. Did not settle"));
        assert_eq!(&text[time], "0:04.0");
        assert_eq!(caption(&Image::Unavailable(NoImage::NotInTime)), None);
    }

    #[test]
    fn fallback_evidence_names_no_control_and_flags_the_missing_check() {
        let facts = facts(&event(Target::Fallback {
            at: Point { x: 12.5, y: 40. },
            secure_field_check: SecureFieldCheck::Unavailable,
        }));
        assert!(facts.iter().all(|fact| fact.name != "Label"));
        let value = |wanted| &facts.iter().find(|fact| fact.name == wanted).unwrap().value;
        assert_eq!(value("Target"), "Could not be identified");
        assert!(value("Source").starts_with("Fallback evidence"));
        assert!(value("Check").starts_with("Secure-field check unavailable"));
    }

    #[test]
    fn a_mark_is_a_fraction_of_the_image() {
        let screenshot = screenshot(800, 600);
        let control = |bounds| Target::Accessibility {
            role: "AXButton".into(),
            label: None,
            bounds,
        };
        let bounds = |x| Bounds {
            x,
            y: 30.,
            width: 100.,
            height: 60.,
        };
        let expected = Mark::Area {
            left: 0.5,
            top: 0.1,
            width: 0.25,
            height: 0.2,
            has_label: true,
        };
        let mark = |target| {
            let marks = marks(&event(target).action, &screenshot).into_iter();
            marks.map(|(mark, _)| mark).next()
        };
        assert_eq!(mark(control(Some(bounds(200.)))), Some(expected));
        assert_eq!(mark(control(Some(bounds(400.)))), None);
        assert_eq!(mark(control(None)), None);
        let point = Target::Fallback {
            at: Point { x: 100., y: 150. },
            secure_field_check: SecureFieldCheck::Unavailable,
        };
        let expected = Mark::Point {
            left: 0.25,
            top: 0.5,
            label: "Click point".into(),
        };
        assert_eq!(mark(point), Some(expected));
    }

    fn interaction() -> Interaction {
        let event = event(Target::Accessibility {
            role: "AXRow".into(),
            label: None,
            bounds: None,
        });
        event.action.interaction().unwrap().clone()
    }

    fn scroll() -> Event {
        Event {
            action: Action::Scroll(Box::new(Scroll {
                interaction: interaction(),
                at: Point { x: 100., y: 150. },
                extent: Extent {
                    down: 340,
                    right: 1,
                    ..Extent::default()
                },
                end_ms: 5100,
                is_complete: true,
            })),
            ..event(interaction().target)
        }
    }

    /// On a window at 400 × 300 points, from 100, 150 to 200, 300 and out of it.
    fn drag(is_complete: bool) -> Event {
        let mut path = DragPath::new(Point { x: 100., y: 150. }, Point { x: 200., y: 300. });
        path.extend(Point { x: 500., y: 300. });
        Event {
            action: Action::Drag(Box::new(Drag {
                interaction: interaction(),
                button: Button::Main,
                path,
                end_ms: 5100,
                is_complete,
            })),
            ..event(interaction().target)
        }
    }

    fn values(event: &Event) -> Vec<(&'static str, String)> {
        let facts = facts(event).into_iter();
        facts.map(|fact| (fact.name, fact.value)).collect()
    }

    #[test]
    fn scrolling_shows_its_direction_extent_and_times() {
        let event = scroll();
        let values = values(&event);
        assert_eq!(values[0], ("Action", "Scroll".into()));
        assert_eq!(values[1], ("Recorded at", "0:04.2 to 0:05.1".into()));
        let extent = "340 points down, 1 point right";
        assert_eq!(values[2], ("Extent", extent.into()));
        let expected = Mark::Point {
            left: 0.25,
            top: 0.5,
            label: "Scroll ↓ 340 down".into(),
        };
        let marks = marks(&event.action, &screenshot(800, 600));
        assert_eq!((marks.len(), &marks[0].0), (1, &expected));
    }

    #[test]
    fn a_drag_shows_its_path_even_where_it_leaves_the_image() {
        let event = drag(true);
        let marks = marks(&event.action, &screenshot(800, 600));
        let expected = Mark::Path {
            points: vec![(0.25, 0.5), (0.5, 1.), (1.25, 1.)],
            end_label: "Drag end",
        };
        let (path, about) = marks.last().unwrap();
        assert_eq!(*path, expected);
        assert!(about.contains("outside the image"));
        assert!(!is_incomplete(&event.action));
        assert!(values(&event).iter().all(|(name, _)| *name != "Incomplete"));
    }

    #[test]
    fn a_gesture_that_was_cut_off_says_so_and_claims_no_end() {
        let event = drag(false);
        let names: Vec<_> = values(&event).into_iter().map(|(name, _)| name).collect();
        assert!(names.contains(&"Incomplete") && names.contains(&"Last seen"));
        assert!(!names.contains(&"To"));
        let marks = marks(&event.action, &screenshot(800, 600));
        assert!(marks.iter().any(|(mark, _)| matches!(
            mark,
            Mark::Path {
                end_label: "Last seen",
                ..
            }
        )));
    }

    #[test]
    fn an_image_that_is_not_as_recorded_is_never_shown() {
        let mut file = io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(4, 2, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut file, ImageFormat::Png)
            .unwrap();
        let file = file.into_inner();
        let shown = decode(Ok(file.clone()), &screenshot(4, 2)).unwrap();
        assert_eq!(shown.as_bytes(0).unwrap()[..4], [30, 20, 10, 255]);

        let problem = |file, screenshot| decode(file, &screenshot).err().unwrap();
        assert!(problem(Ok(file.clone()), screenshot(2, 4)).contains("size"));
        assert!(problem(Ok(file[..20].to_vec()), screenshot(4, 2)).contains("damaged"));
        let missing = Error::Io("read", io::ErrorKind::NotFound.into());
        assert!(problem(Err(missing), screenshot(4, 2)).contains("missing"));
    }
}
