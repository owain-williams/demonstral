//! What was recorded for a step, in words and in pixels.

use std::{io, ops::Range, sync::Arc};

use demonstral_engine::{
    Action, Button, CapturedText, CutShort, Event, Image, LabelSource, Screenshot,
    SecureFieldCheck, Target, role_name,
};
use demonstral_exporter::annotate;
use demonstral_model::{Annotations, AssetId};
use demonstral_policy::{MaskedArea, mask};
use demonstral_storage::{Error, Pixels};
use gpui::RenderImage;
use image::{Frame, ImageFormat, RgbaImage};

use crate::ui;

/// One thing that was observed.
#[derive(Debug, PartialEq)]
pub struct Fact {
    pub name: &'static str,
    pub value: String,
    /// A time or coordinates, which the brand sets in its monospaced font.
    pub is_trace_data: bool,
    /// Set if it is a captured text, which the user can remove.
    pub captured: Option<CapturedText>,
}

impl Fact {
    fn text(name: &'static str, value: impl Into<String>) -> Self {
        Self {
            name,
            value: value.into(),
            is_trace_data: false,
            captured: None,
        }
    }

    /// A captured text, or what the user made of it. `describe` adds to the original only.
    fn captured(
        name: &'static str,
        event: &Event,
        which: CapturedText,
        missing: &str,
        describe: impl FnOnce(&str) -> String,
    ) -> Self {
        let is_redacted = event.redacted.contains(&which);
        let text = event.text(which);
        let value = match text {
            Some(text) if is_redacted => format!("{text} (human-provided)"),
            Some(text) => describe(text),
            None if is_redacted => "Removed by you".into(),
            None => missing.into(),
        };
        Self {
            captured: text.filter(|text| !text.trim().is_empty()).map(|_| which),
            ..Self::text(name, value)
        }
    }

    fn trace_data(name: &'static str, value: String) -> Self {
        Self {
            name,
            value,
            is_trace_data: true,
            captured: None,
        }
    }
}

pub fn action_name(action: &Action) -> &'static str {
    match action {
        Action::Checkpoint(_) => "Checkpoint",
        Action::Click(_) => "Click",
        Action::DoubleClick(_) => "Double-click",
        Action::RightClick(_) => "Right-click",
        Action::Scroll(_) => "Scroll",
        Action::Drag(_) => "Drag",
        Action::Focus(_) => "Focus change",
        Action::TextEntry(_) => "Text entry",
        Action::WindowChange(_) => "Window change",
        Action::ScopeChange(_) => "Scope change",
    }
}

/// What is missing or doubtful about the evidence of an event that should have some.
pub fn incomplete(event: &Event, is_missing: impl Fn(AssetId) -> bool) -> Option<String> {
    let mut problems = Vec::new();
    if let Some((before, after)) = event.action.images() {
        // A checkpoint is not missing one from before: it never has any.
        let before = before.map(|image| ("Before image", image));
        let name = if before.is_some() {
            "After image"
        } else {
            "Image"
        };
        for (name, image) in before.into_iter().chain([(name, after)]) {
            let problem = match image {
                Image::Unavailable(reason) => format!("unavailable: {reason}"),
                Image::Captured(shown) | Image::DidNotSettle(shown) if is_missing(shown.asset) => {
                    "cannot be shown: its file is missing".into()
                }
                Image::DidNotSettle(_) => "did not settle".into(),
                Image::Captured(_) => continue,
            };
            problems.push(format!("{name} {problem}"));
        }
    }
    if event.action.cut_short().is_some() {
        problems.push("Its end was not recorded".into());
    }
    (!problems.is_empty()).then(|| format!("Incomplete evidence: {}", problems.join("; ")))
}

/// What was observed. Images are described separately.
pub fn facts(event: &Event) -> Vec<Fact> {
    let time = Fact::trace_data("Recorded at", ui::format_moment(event.at_ms));
    let action = action_name(&event.action);
    let target = match &event.action {
        Action::Checkpoint(checkpoint) => {
            let mut facts = window_facts(action, event, time);
            facts.push(checkpoint_label(event));
            if checkpoint.image.screenshot().is_some() {
                facts.push(Fact::text(
                    "Image",
                    "Of the window at this moment. A checkpoint has none from before.",
                ));
            }
            return facts;
        }
        Action::WindowChange(_) => return window_facts(action, event, time),
        Action::ScopeChange(_) => {
            let mut facts = window_facts(action, event, time);
            facts.push(Fact::text(
                "Added",
                "By you, with “Add this window”. Nothing in this window was captured before.",
            ));
            return facts;
        }
        Action::Click(on) => &on.target,
        Action::DoubleClick(on) => &on.target,
        Action::RightClick(on) => &on.target,
        Action::Scroll(scroll) => &scroll.on.target,
        Action::Drag(drag) => &drag.on.target,
        Action::Focus(focus) => &focus.target,
        Action::TextEntry(field) => &field.target,
    };
    let mut facts = vec![Fact::text("Action", action), time];
    facts.extend(course(&event.action));
    facts.extend(window(event));
    match target {
        Target::Accessibility {
            role,
            label,
            bounds,
        } => {
            facts.push(Fact::text("Target", role_name(role)));
            let source = match label.as_ref().and_then(|label| label.source) {
                Some(LabelSource::Title) => " (from its title)",
                Some(LabelSource::Description) => " (from its description)",
                None => "",
            };
            let which = CapturedText::Label;
            facts.push(Fact::captured(
                "Label",
                event,
                which,
                "Not available",
                |text| format!("“{text}”{source}"),
            ));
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
                "Fallback evidence. The point shows where the pointer was, and does not identify \
                 the control.",
            ));
            facts.push(Fact::text(
                "Check",
                "Secure-field check unavailable. Make sure that this was not a password field.",
            ));
        }
    }
    if matches!(event.action, Action::TextEntry(_)) {
        facts.push(Fact::text(
            "Typed text",
            "Not recorded, and it is unknown whether there was any. Images of other steps can \
             show it.",
        ));
    }
    facts
}

/// Always the user's own words, also if they were replaced.
fn checkpoint_label(event: &Event) -> Fact {
    let which = CapturedText::Label;
    let authored = |text: &str| format!("“{text}” (human-authored)");
    let mut fact = Fact::captured("Label", event, which, "No label", authored);
    if let Some(text) = event.text(which) {
        fact.value = authored(text);
    }
    fact
}

/// The window that something happened in.
fn window(event: &Event) -> [Fact; 2] {
    let (app, title) = (CapturedText::App, CapturedText::WindowTitle);
    [
        Fact::captured("App", event, app, "Not available", str::to_owned),
        Fact::captured("Window", event, title, "Untitled window", str::to_owned),
    ]
}

/// Includes the number that the window has in the export.
fn window_facts(action: &'static str, event: &Event, time: Fact) -> Vec<Fact> {
    let mut facts = vec![Fact::text("Action", action), time];
    facts.extend(window(event));
    let number = event.action.window().map(|window| window.number);
    facts.extend(number.map(|number| Fact::text("Window number", number.to_string())));
    facts
}

/// How far a scroll or drag went, and when it ended. Nothing for any other action.
fn course(action: &Action) -> Vec<Fact> {
    let mut facts = Vec::new();
    if let Some(end_ms) = action.end_ms() {
        let name = if action.cut_short().is_some() {
            "Recorded until"
        } else {
            "Ended at"
        };
        facts.push(Fact::trace_data(name, ui::format_moment(end_ms)));
    }
    let less = || "Less than a point".to_owned();
    match action {
        Action::Scroll(scroll) => {
            let extent = scroll.extent.describe().unwrap_or_else(less);
            facts.push(Fact::trace_data("Scrolled", extent));
        }
        Action::Drag(drag) => {
            if drag.button == Button::Right {
                facts.push(Fact::text("Button", "Right, or main with Control held"));
            }
            if let [start, .., end] = &drag.path[..] {
                let way = format!(
                    "From {:.0}, {:.0} to {:.0}, {:.0} from the window's top left",
                    start.x, start.y, end.x, end.y
                );
                facts.push(Fact::trace_data("Path", way));
            }
            if let Some(distance) = drag.distance() {
                let distance = distance.describe();
                facts.push(Fact::trace_data(
                    "Distance",
                    distance.unwrap_or_else(|| "Back to where it began".into()),
                ));
            }
        }
        _ => {}
    }
    let why = action.cut_short().map(|cut_short| match cut_short {
        CutShort::BrokeOff => {
            "Recording paused, was suspended or stopped before this ended. It may have gone on."
        }
        CutShort::InputMissed => "Some input was missed before this ended. It may have gone on.",
        CutShort::LeftWindow => {
            "The pointer left the area of the window, so the rest of the drag was not recorded."
        }
    });
    facts.extend(why.map(|why| Fact::text("Incomplete", why)));
    facts
}

/// What stands in for the instruction of a step where text was entered, until the user writes
/// one.
pub fn text_entry(event: Option<&Event>) -> String {
    let label = CapturedText::Label;
    let label = match event {
        Some(event) => match event.text(label) {
            Some(text) => format!("“{text}”"),
            None if event.redacted.contains(&label) => "label removed".into(),
            None => "label unavailable".into(),
        },
        None => "label unavailable".into(),
    };
    format!("Text entry: needs your input ({label})")
}

/// Why an event has no images, if it is of a kind that never has any.
pub fn no_images(event: &Event) -> Option<&'static str> {
    match event.action {
        Action::Click(_)
        | Action::DoubleClick(_)
        | Action::RightClick(_)
        | Action::Scroll(_)
        | Action::Drag(_)
        | Action::Checkpoint(_) => None,
        Action::Focus(_) => Some("No image is recorded for a change of focus."),
        Action::WindowChange(_) => Some("No image is recorded for a change of window."),
        Action::ScopeChange(_) => Some("No image is recorded when a window is added."),
        Action::TextEntry(_) => {
            Some("No image is recorded for a text entry, because it could show what was typed.")
        }
    }
}

/// What to mark on an image of an event, and how to explain that below it.
#[derive(Debug, Default)]
pub struct Marks {
    pub target: Option<Mark>,
    /// The way of a drag from its start to its end, as fractions of the image's width and height.
    /// Can lead out of a cropped image.
    pub path: Vec<(f32, f32)>,
    /// Names a point.
    pub point: &'static str,
    /// Names the last point of the path.
    pub end: &'static str,
    /// Empty if nothing is marked.
    pub caption: String,
}

/// `None` if the event is not something done with the pointer.
pub fn marks(event: &Event, screenshot: &Screenshot) -> Option<Marks> {
    let target = mark(&event.action.interaction()?.target, screenshot);
    let (what, point, of_point) = match &event.action {
        Action::Scroll(_) => (
            "what the pointer was over at the start of the scroll",
            "Pointer",
            "where the pointer was at the start of the scroll",
        ),
        Action::Drag(_) => ("what the drag began on", "Start", "where the drag began"),
        Action::DoubleClick(_) => (
            "the target of the double-click",
            "Click point",
            "the point that was clicked",
        ),
        Action::RightClick(_) => (
            "the target of the right-click",
            "Click point",
            "the point that was clicked",
        ),
        _ => (
            "the target of the click",
            "Click point",
            "the point that was clicked",
        ),
    };
    let mut caption = match target {
        Some(Mark::Area { .. }) => format!(" Outlined: {what}."),
        Some(Mark::Point { .. }) => format!(" Marked: {of_point}."),
        None => String::new(),
    };
    let mut path = Vec::new();
    let mut end = "";
    if let Action::Drag(drag) = &event.action
        && drag.path.len() > 1
    {
        let place = |at| {
            let (x, y) = screenshot.pixel_at(at);
            let (width, height) = (screenshot.width, screenshot.height);
            (
                (x / f64::from(width)) as f32,
                (y / f64::from(height)) as f32,
            )
        };
        path = drag.path.iter().copied().map(place).collect();
        end = if drag.cut_short.is_some() {
            "Last recorded point"
        } else {
            "End"
        };
        caption.push_str(" Drawn: the path of the drag, from the dot to the ring.");
    }
    Some(Marks {
        target,
        path,
        point,
        end,
        caption,
    })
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
    /// The control is unknown, so only where the pointer was can be shown.
    Point { left: f32, top: f32 },
}

/// `None` if the position is unknown or not in the image.
fn mark(target: &Target, screenshot: &Screenshot) -> Option<Mark> {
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
    size: (u32, u32),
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
    if pixels.dimensions() != size {
        return Err("its file does not have the size that was recorded");
    }
    swap_red_and_blue(&mut pixels);
    Ok(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

/// The image with its annotations, as `demonstral_exporter::annotate` draws them for the bundle.
/// `scale` is in pixels per point. The error completes "The image cannot be shown: …". Can take a
/// while.
pub fn annotated(
    image: &RenderImage,
    annotations: &Annotations,
    scale: f64,
    is_whole: bool,
) -> Result<Arc<RenderImage>, &'static str> {
    const PROBLEM: &str = "its annotations could not be drawn";
    let size = image.size(0);
    let mut pixels = Pixels {
        width: size.width.0 as u32,
        height: size.height.0 as u32,
        rgba: image.as_bytes(0).ok_or(PROBLEM)?.to_vec(),
    };
    swap_red_and_blue(&mut pixels.rgba);
    let Pixels {
        width,
        height,
        mut rgba,
    } = annotate(pixels, annotations, scale, is_whole).ok_or(PROBLEM)?;
    swap_red_and_blue(&mut rgba);
    let pixels = RgbaImage::from_raw(width, height, rgba).ok_or(PROBLEM)?;
    Ok(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

/// GPUI wants BGRA, everything else RGBA.
fn swap_red_and_blue(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
}

/// The same image with these areas in solid black. The error completes "The image cannot be
/// shown: …".
pub fn covered(
    image: &RenderImage,
    areas: &[MaskedArea],
) -> Result<Arc<RenderImage>, &'static str> {
    const PROBLEM: &str = "the redacted copy could not be made";
    let size = image.size(0);
    let (width, height) = (size.width.0 as u32, size.height.0 as u32);
    let mut pixels = image.as_bytes(0).ok_or(PROBLEM)?.to_vec();
    mask(&mut pixels, width, areas);
    let pixels = RgbaImage::from_raw(width, height, pixels).ok_or(PROBLEM)?;
    Ok(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

#[cfg(test)]
mod tests {
    use demonstral_engine::{
        Bounds, Drag, Extent, FocusedControl, Interaction, Label, Mapping, NoImage, Point, Scope,
        ScreenPoint, Scroll, WindowContext,
    };
    use demonstral_model::{Area, AssetId, EventId};

    use super::*;

    fn event(target: Target) -> Event {
        let none = Image::Unavailable(NoImage::NotInTime);
        Event {
            id: EventId(1),
            at_ms: 4210,
            action: Action::Click(Box::new(Interaction {
                window: WindowContext {
                    app: Some("Fixture".into()),
                    title: Some("Fixture Controls".into()),
                    number: 1,
                },
                target,
                before: none,
                after: none,
            })),
            evidence: Vec::new(),
            redacted: Vec::new(),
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
                source: Some(LabelSource::Title),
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
    fn changes_of_window_and_scope_name_the_window_and_say_why_there_is_no_image() {
        let mut event = event(Target::Fallback {
            at: Point { x: 1., y: 2. },
            secure_field_check: SecureFieldCheck::Unavailable,
        });
        let mut window = event.action.window().unwrap().clone();
        window.number = 2;
        let used = Box::new(demonstral_engine::WindowUsed { window });
        for (action, name) in [
            (Action::WindowChange(used.clone()), "Window change"),
            (Action::ScopeChange(used), "Scope change"),
        ] {
            event.action = action;
            let facts = facts(&event);
            let values: Vec<_> = facts.iter().map(|fact| (fact.name, &*fact.value)).collect();
            assert_eq!(
                values[..5],
                [
                    ("Action", name),
                    ("Recorded at", "0:04.2"),
                    ("App", "Fixture"),
                    ("Window", "Fixture Controls"),
                    ("Window number", "2"),
                ]
            );
            assert!(no_images(&event).is_some());
        }
    }

    #[test]
    fn the_label_of_a_checkpoint_is_always_human_authored() {
        let mut event = event(Target::Fallback {
            at: Point { x: 1., y: 2. },
            secure_field_check: SecureFieldCheck::Unavailable,
        });
        let checkpoint = demonstral_engine::Checkpoint {
            label: Some("Price shown".into()),
            window: event.action.window().cloned(),
            image: Image::Captured(screenshot(4, 2)),
        };
        event.action = Action::Checkpoint(Box::new(checkpoint));
        let value = |event: &Event, name| {
            let facts = facts(event);
            let fact = facts.into_iter().find(|fact| fact.name == name);
            fact.unwrap().value
        };
        assert_eq!(value(&event, "Action"), "Checkpoint");
        assert_eq!(value(&event, "App"), "Fixture");
        assert_eq!(value(&event, "Label"), "“Price shown” (human-authored)");
        assert!(value(&event, "Image").contains("at this moment"));
        assert_eq!(no_images(&event), None);
        // It never has an image from before, so that is not a gap in its evidence.
        assert_eq!(incomplete(&event, |_| false), None);
        assert!(incomplete(&event, |_| true).unwrap().contains("missing"));
        let label = CapturedText::Label;
        event.redact_text(label, Some("Total".into()));
        assert_eq!(value(&event, "Label"), "“Total” (human-authored)");
        event.redact_text(label, None);
        assert_eq!(value(&event, "Label"), "Removed by you");
    }

    #[test]
    fn what_the_user_removed_or_replaced_is_told_apart_from_what_was_captured() {
        let mut event = event(Target::Accessibility {
            role: "AXButton".into(),
            label: Some(Label {
                text: "Approve".into(),
                source: Some(LabelSource::Title),
            }),
            bounds: None,
        });
        event.redact_text(CapturedText::Label, Some("Submit".into()));
        event.redact_text(CapturedText::App, None);
        let facts = facts(&event);
        let fact = |name| facts.iter().find(|fact| fact.name == name).unwrap();
        assert_eq!(fact("Label").value, "Submit (human-provided)");
        assert_eq!(fact("Label").captured, Some(CapturedText::Label));
        assert_eq!(fact("App").value, "Removed by you");
        assert_eq!(fact("App").captured, None);
        assert_eq!(fact("Window").captured, Some(CapturedText::WindowTitle));
        assert_eq!(fact("Target").captured, None);
    }

    #[test]
    fn a_text_entry_names_the_field_and_says_what_is_not_known() {
        let field = |label: Option<&str>| {
            let mut event = event(Target::Accessibility {
                role: "AXTextField".into(),
                label: label.map(|text| Label {
                    text: text.into(),
                    source: Some(LabelSource::Description),
                }),
                bounds: None,
            });
            if let Action::Click(click) = event.action {
                event.action = Action::TextEntry(Box::new(FocusedControl {
                    window: click.window,
                    target: click.target,
                }));
            }
            event
        };
        let mut note = field(Some("Note"));
        let facts = facts(&note);
        let value = |wanted| &facts.iter().find(|fact| fact.name == wanted).unwrap().value;
        assert_eq!(value("Action"), "Text entry");
        assert_eq!(value("Label"), "“Note” (from its description)");
        assert!(value("Typed text").starts_with("Not recorded"));
        let placeholder = |event: &Event| text_entry(Some(event));
        let expected = "Text entry: needs your input (“Note”)";
        assert_eq!(placeholder(&note), expected);
        let expected = "Text entry: needs your input (label unavailable)";
        assert_eq!(placeholder(&field(None)), expected);
        note.redact_text(CapturedText::Label, None);
        assert!(placeholder(&note).ends_with("(label removed)"));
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
        let shown = decode(Ok(file.clone()), (4, 2)).unwrap();
        assert_eq!(shown.as_bytes(0).unwrap()[..4], [30, 20, 10, 255]);

        let problem = |file, size| decode(file, size).err().unwrap();
        assert!(problem(Ok(file.clone()), (2, 4)).contains("size"));
        assert!(problem(Ok(file[..20].to_vec()), (4, 2)).contains("damaged"));
        let missing = Error::Io("read", io::ErrorKind::NotFound.into());
        assert!(problem(Err(missing), (4, 2)).contains("missing"));
    }

    /// A drag over 100 points to the right in a window with the pointer in its corner.
    fn drag(cut_short: Option<CutShort>) -> Event {
        let mut event = event(Target::Fallback {
            at: Point { x: 100., y: 150. },
            secure_field_check: SecureFieldCheck::Unavailable,
        });
        let Action::Click(on) = event.action else {
            unreachable!()
        };
        event.action = Action::Drag(Box::new(Drag {
            on: *on,
            button: Button::Main,
            end_ms: 5300,
            path: [(100., 150.), (200., 30.), (200., 150.)]
                .map(|(x, y)| Point { x, y })
                .into(),
            cut_short,
        }));
        event
    }

    fn value<'a>(facts: &'a [Fact], name: &str) -> Option<&'a str> {
        let fact = facts.iter().find(|fact| fact.name == name)?;
        Some(&fact.value)
    }

    #[test]
    fn a_scroll_is_described_with_its_direction_extent_and_end() {
        let mut event = drag(None);
        let Action::Drag(drag) = event.action else {
            unreachable!()
        };
        let mut scroll = Scroll {
            on: drag.on,
            end_ms: 6100,
            extent: Extent::new(0., 800.),
            cut_short: None,
        };
        event.action = Action::Scroll(Box::new(scroll.clone()));
        let whole = facts(&event);
        assert_eq!(value(&whole, "Action"), Some("Scroll"));
        assert_eq!(value(&whole, "Recorded at"), Some("0:04.2"));
        assert_eq!(value(&whole, "Ended at"), Some("0:06.1"));
        assert_eq!(value(&whole, "Scrolled"), Some("800 points down"));
        assert_eq!(value(&whole, "Incomplete"), None);
        let marks = marks(&event, &screenshot(800, 600)).unwrap();
        assert!(marks.path.is_empty());
        assert_eq!(marks.point, "Pointer");

        for (why, says) in [
            (CutShort::BrokeOff, "paused"),
            (CutShort::InputMissed, "missed"),
        ] {
            scroll.cut_short = Some(why);
            event.action = Action::Scroll(Box::new(scroll.clone()));
            let cut_short = facts(&event);
            assert_eq!(value(&cut_short, "Ended at"), None);
            assert_eq!(value(&cut_short, "Recorded until"), Some("0:06.1"));
            assert!(value(&cut_short, "Incomplete").unwrap().contains(says));
        }
    }

    #[test]
    fn the_path_of_a_drag_is_placed_on_the_image_even_if_that_is_cropped() {
        let whole = screenshot(800, 600);
        let marked = marks(&drag(None), &whole).unwrap();
        assert_eq!(marked.path, [(0.25, 0.5), (0.5, 0.1), (0.5, 0.5)]);
        assert_eq!((marked.point, marked.end), ("Start", "End"));
        assert!(marked.caption.contains("path of the drag"));
        let right_half = whole.cropped(Area {
            x: 400,
            y: 0,
            width: 400,
            height: 600,
        });
        let marked = marks(&drag(None), &right_half).unwrap();
        assert_eq!(marked.target, None, "the start is outside");
        assert_eq!(marked.path, [(-0.5, 0.5), (0., 0.1), (0., 0.5)]);

        let left = drag(Some(CutShort::LeftWindow));
        assert_eq!(marks(&left, &whole).unwrap().end, "Last recorded point");
        let facts = facts(&left);
        let path = "From 100, 150 to 200, 150 from the window's top left";
        assert_eq!(value(&facts, "Path"), Some(path));
        assert_eq!(value(&facts, "Distance"), None);
        assert!(value(&facts, "Incomplete").unwrap().contains("left"));
    }
}
