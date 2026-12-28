//! What was recorded for a step, in words and in pixels.

use std::{io, ops::Range, sync::Arc};

use demonstral_engine::{
    Action, Event, Image, LabelSource, NoImage, Screenshot, SecureFieldCheck, Target,
    WindowContext, role_name,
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
    let time = Fact::trace_data("Recorded at", ui::format_moment(event.at_ms));
    let click = match &event.action {
        Action::Checkpoint { label } => {
            let label = label.as_deref().unwrap_or("No label");
            return vec![
                Fact::text("Action", "Checkpoint"),
                time,
                Fact::text("Label", label),
            ];
        }
        Action::WindowChange { window } => return in_window("Window change", time, window),
        Action::ScopeChange { added } => return in_window("Window added", time, added),
        Action::Click(click) => click,
    };
    let mut facts = in_window("Click", time, &click.window);
    match &click.target {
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
            facts.push(Fact::trace_data(
                "Position",
                format!("Point {:.0}, {:.0} from the window's top left", at.x, at.y),
            ));
            facts.push(Fact::text(
                "Source",
                "Fallback evidence. The point shows where the click was, and does not identify \
                 the control.",
            ));
            facts.push(Fact::text(
                "Check",
                "Secure-field check unavailable. Make sure that this was not a password field.",
            ));
        }
    }
    facts
}

fn in_window(action: &'static str, time: Fact, window: &WindowContext) -> Vec<Fact> {
    vec![
        Fact::text("Action", action),
        time,
        Fact::text("App", &*window.app),
        Fact::text("Window", title(window)),
    ]
}

pub fn title(window: &WindowContext) -> &str {
    window.title.as_deref().unwrap_or("Untitled window")
}

pub fn target(event: &Event) -> Option<&Target> {
    match &event.action {
        Action::Click(click) => Some(&click.target),
        Action::WindowChange { .. } | Action::ScopeChange { .. } | Action::Checkpoint { .. } => {
            None
        }
    }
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
        NoImage::NotInTime => "none was taken close enough to the click",
        NoImage::NextInteraction => "the next action came first",
        NoImage::Paused => "recording paused or was suspended first",
        NoImage::Stopped => "recording stopped first",
    }
}

/// Where to mark the target on an image, as fractions of its width and height. That way it
/// fits at any size the image is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Area {
        left: f32,
        top: f32,
        width: f32,
        height: f32,
    },
    /// The control is unknown, so only the click itself can be shown.
    Point { left: f32, top: f32 },
}

/// `None` if the position is unknown or not in the image.
pub fn mark(target: &Target, screenshot: &Screenshot) -> Option<Mark> {
    let across = |x: f64| (x / f64::from(screenshot.width)) as f32;
    let down = |y: f64| (y / f64::from(screenshot.height)) as f32;
    match target {
        Target::Accessibility { bounds, .. } => {
            let area = screenshot.area_of((*bounds)?)?;
            Some(Mark::Area {
                left: across(area.x),
                top: down(area.y),
                width: across(area.width),
                height: down(area.height),
            })
        }
        Target::Fallback { at, .. } => {
            let (x, y) = screenshot.pixel_of(*at)?;
            Some(Mark::Point {
                left: across(x),
                top: down(y),
            })
        }
    }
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
    use demonstral_engine::{Bounds, Click, Label, Mapping, Point, Scope, ScreenPoint};
    use demonstral_model::{AssetId, EventId};

    use super::*;

    fn event(target: Target) -> Event {
        let none = Image::Unavailable(NoImage::NotInTime);
        Event {
            id: EventId(1),
            at_ms: 4210,
            action: Action::Click(Box::new(Click {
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
    fn a_change_of_window_names_the_window_and_has_no_target() {
        let window = WindowContext {
            app: "Notes".into(),
            title: None,
        };
        let event = Event {
            action: Action::WindowChange { window },
            ..event(Target::Fallback {
                at: Point { x: 0., y: 0. },
                secure_field_check: SecureFieldCheck::Unavailable,
            })
        };
        let facts = facts(&event);
        let told: Vec<_> = facts.iter().map(|fact| (fact.name, &*fact.value)).collect();
        assert_eq!(told[0], ("Action", "Window change"));
        assert_eq!(told[2..], [("App", "Notes"), ("Window", "Untitled window")]);
        assert_eq!(target(&event), None);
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
        };
        assert_eq!(
            mark(&control(Some(bounds(200.))), &screenshot),
            Some(expected)
        );
        assert_eq!(mark(&control(Some(bounds(400.))), &screenshot), None);
        assert_eq!(mark(&control(None), &screenshot), None);
        let point = Target::Fallback {
            at: Point { x: 100., y: 150. },
            secure_field_check: SecureFieldCheck::Unavailable,
        };
        let expected = Mark::Point {
            left: 0.25,
            top: 0.5,
        };
        assert_eq!(mark(&point, &screenshot), Some(expected));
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
