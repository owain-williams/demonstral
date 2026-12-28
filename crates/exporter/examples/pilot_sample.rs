//! Makes the sample bundle of the pilot kit, in `docs/pilot/sample`. Everything in it is made up:
//! nothing is recorded, and the screens are drawn here. It goes through the same storage, review
//! and export as a recording.
//!
//! ```sh
//! cargo run -p demonstral-exporter --example pilot_sample -- docs/pilot/sample/bundle
//! ```

use std::{env, error::Error, path::Path, time::SystemTime};

use demonstral_engine::{
    Action, Bounds, Click, FocusedControl, Image, Label, LabelSource, Mapping, Scope, ScreenPoint,
    Screenshot, SessionAction, Shot, Target, WindowContext,
};
use demonstral_exporter::{Existing, Format, Preview};
use demonstral_model::{
    ApprovalGate, BranchNote, Decision, Details, Parameter, ParameterType, Workflow,
};
use demonstral_storage::{Recording, SessionStore};
use swash::{
    FontRef,
    scale::{Render, ScaleContext, Source},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const FONT: &[u8] = include_bytes!("../../../brand/typography/Inter_400Regular.ttf");

/// Pixels per point.
const SCALE: u32 = 2;
const WIDTH: u32 = 440 * SCALE;
const HEIGHT: u32 = 320 * SCALE;

const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [20, 20, 20];
const GREY: [u8; 3] = [225, 225, 225];
const BLUE: [u8; 3] = [170, 205, 255];

const fn area(x: f64, y: f64, width: f64) -> Bounds {
    Bounds {
        x,
        y,
        width,
        height: 28.,
    }
}
const BIRCH: Bounds = area(20., 86., 130.);
const CEDAR: Bounds = area(160., 86., 130.);
const TEAM: Bounds = area(20., 150., 270.);
const CHECK: Bounds = area(20., 194., 150.);
const RESERVE: Bounds = area(20., 272., 130.);

fn main() -> Result<()> {
    let destination = env::args_os().nth(1).ok_or("Say where to put the bundle")?;
    let root = tempfile::tempdir()?;
    let store = SessionStore::new(root.path().join("Sessions"));
    let id = store.create("Pilot sample", "")?;
    store.transition(id, SessionAction::MakeReady)?;
    let mut recording = store.start_recording(id)?;
    record(&mut recording)?;
    recording.finish(26_000)?;

    let mut workflow = store.open(id)?.workflow;
    author(&mut workflow)?;
    store.save_workflow(id, &workflow)?;

    let preview = Preview::new(&store, id, &|| false)?;
    preview
        .export(
            &store,
            Path::new(&destination),
            Format::Folder,
            Existing::Keep,
            SystemTime::now(),
            &|| false,
        )?
        .marked?;
    println!("Sample bundle: {}", Path::new(&destination).display());
    Ok(())
}

/// A room is chosen, a team name is entered and the room is checked. Then there is a pause.
fn record(recording: &mut Recording) -> Result<()> {
    let start = image(recording, 1_600, &screen(false, false, false))?;
    let chosen = image(recording, 2_700, &screen(true, false, false))?;
    click(recording, 2_000, "Birch Room", BIRCH, start, chosen)?;
    let field = FocusedControl {
        window: window(),
        target: control("AXTextField", "Team name", TEAM),
    };
    recording.append(5_000, Action::TextEntry(Box::new(field)), Vec::new())?;
    let named = image(recording, 11_500, &screen(true, true, false))?;
    let checked = image(recording, 12_800, &screen(true, true, true))?;
    click(
        recording,
        12_000,
        "Check availability",
        CHECK,
        named,
        checked,
    )?;
    recording.transition(SessionAction::Pause, 16_000)?;
    recording.transition(SessionAction::Resume, 24_000)?;
    Ok(())
}

fn window() -> WindowContext {
    WindowContext {
        app: Some("Sample Rooms (made up)".into()),
        title: None,
    }
}

fn control(role: &str, label: &str, bounds: Bounds) -> Target {
    Target::Accessibility {
        role: role.into(),
        label: Some(Label {
            text: label.into(),
            source: Some(LabelSource::Title),
        }),
        bounds: Some(bounds),
    }
}

fn click(
    recording: &mut Recording,
    at_ms: u64,
    label: &str,
    bounds: Bounds,
    before: Screenshot,
    after: Screenshot,
) -> Result<()> {
    let click = Click {
        window: window(),
        target: control("AXButton", label, bounds),
        before: Image::Captured(before),
        after: Image::Captured(after),
    };
    let evidence = vec![before.asset, after.asset];
    recording.append(at_ms, Action::Click(Box::new(click)), evidence)?;
    Ok(())
}

fn image(recording: &mut Recording, at_ms: u64, canvas: &Canvas) -> Result<Screenshot> {
    let origin = ScreenPoint { x: 100., y: 100. };
    let shot = Shot {
        scope: Scope::Window(1),
        width: WIDTH,
        height: HEIGHT,
        mapping: Mapping {
            origin,
            scale: SCALE.into(),
        },
        window: origin,
        pixels: canvas.pixels.clone(),
    };
    Ok(Screenshot {
        asset: recording.save_shot(&shot)?,
        scope: shot.scope,
        taken_from_ms: at_ms,
        taken_until_ms: at_ms + 40,
        width: WIDTH,
        height: HEIGHT,
        mapping: shot.mapping,
        window: Some(origin),
    })
}

/// What a person would write and decide during the review.
fn author(workflow: &mut Workflow) -> Result<()> {
    workflow.set_goal(
        "SAMPLE, NOT A PILOT RESULT: find out whether a meeting room is available for a team, \
         ready for someone to approve the reservation",
    );
    workflow.edit_details(|details| {
        *details = Details {
            trigger: Some("A team asks for a meeting room.".into()),
            prerequisites: vec!["Sample Rooms is open at its first page.".into()],
            assumptions: vec!["Sample Rooms does not exist. Its screens were drawn.".into()],
            limitations: vec![
                "This is a sample made from synthetic data by a program. Nobody recorded it, and \
                 it is not a pilot result."
                    .into(),
            ],
            success_criterion: Some(
                "The page says whether {{room}} is available, and nothing has been reserved."
                    .into(),
            ),
            questions: vec!["How long is the reservation for?".into()],
            parameters: vec![
                Parameter {
                    name: "room".into(),
                    kind: ParameterType::Choice,
                    description: "The meeting room to check".into(),
                    options: vec!["Birch Room".into(), "Cedar Room".into()],
                    ..Parameter::default()
                },
                Parameter {
                    name: "team name".into(),
                    description: "The team that the room is for".into(),
                    example: "Sample Team".into(),
                    is_example_safe: true,
                    ..Parameter::default()
                },
            ],
            ..Details::default()
        };
    });

    let ids: Vec<_> = workflow.steps().iter().map(|step| step.id).collect();
    let [room, team, check] = ids[..] else {
        return Err("Three steps were recorded".into());
    };
    workflow.edit_step(room, |step| {
        step.title = Some("Choose the room".into());
        step.instruction = "Click the button of {{room}}.".into();
        step.expected_outcome = Some("The button of {{room}} is highlighted.".into());
        step.observed_outcome = Some("Birch Room was highlighted.".into());
    });
    workflow.edit_step(team, |step| {
        step.title = Some("Enter the team".into());
        step.instruction = "Enter {{team name}} in the field Team name.".into();
        step.expected_outcome = Some("The field shows {{team name}}.".into());
    });
    workflow.edit_step(check, |step| {
        step.title = Some("Check the room".into());
        step.instruction = "Click “Check availability”.".into();
        step.expected_outcome = Some(
            "The page says at what time {{room}} is available, and offers to reserve it.".into(),
        );
        step.observed_outcome = Some("Birch Room was available at 10:00.".into());
        step.branch_notes = vec![BranchNote {
            condition: "The room is not available.".into(),
            outcome: "Choose the other room and check again.".into(),
        }];
    });
    let gate = workflow
        .insert_step_after(check)
        .ok_or("The step is there")?;
    workflow.edit_step(gate, |step| {
        step.title = Some("Get approval".into());
        step.instruction =
            "Report the room and the time. Do not click “Reserve room” without approval.".into();
        step.approval_gate = Some(ApprovalGate {
            name: "Approval of the reservation".into(),
            instruction: "The office manager approves the room and the time.".into(),
        });
    });
    for id in [room, team, check, gate] {
        workflow
            .decide(id, Decision::Reviewed)
            .map_err(|missing| format!("{id}: {missing:?}"))?;
    }
    if !workflow.confirm(true) {
        return Err(format!("Still to do: {:?}", workflow.remaining()).into());
    }
    Ok(())
}

fn screen(is_chosen: bool, is_named: bool, is_checked: bool) -> Canvas {
    let mut canvas = Canvas {
        pixels: [WHITE[0], WHITE[1], WHITE[2], 255].repeat((WIDTH * HEIGHT) as usize),
    };
    canvas.text(20., 24., 11., "SAMPLE. Made-up app and data.");
    canvas.text(20., 50., 18., "Meeting rooms");
    canvas.text(20., 76., 12., "Room");
    canvas.button(BIRCH, "Birch Room", if is_chosen { BLUE } else { GREY });
    canvas.button(CEDAR, "Cedar Room", GREY);
    canvas.text(20., 140., 12., "Team name");
    canvas.button(TEAM, if is_named { "Sample Team" } else { "" }, WHITE);
    canvas.button(CHECK, "Check availability", GREY);
    if is_checked {
        canvas.text(20., 254., 14., "Birch Room is available at 10:00.");
        canvas.button(RESERVE, "Reserve room", GREY);
    }
    canvas
}

struct Canvas {
    /// RGBA.
    pixels: Vec<u8>,
}

impl Canvas {
    fn fill(&mut self, area: Bounds, colour: [u8; 3]) {
        let pixels = |points: f64| (points * f64::from(SCALE)) as u32;
        for y in pixels(area.y)..pixels(area.y + area.height) {
            for x in pixels(area.x)..pixels(area.x + area.width) {
                self.blend(x, y, colour, 255);
            }
        }
    }

    fn button(&mut self, area: Bounds, label: &str, colour: [u8; 3]) {
        self.fill(area, BLACK);
        let inside = Bounds {
            x: area.x + 1.,
            y: area.y + 1.,
            width: area.width - 2.,
            height: area.height - 2.,
        };
        self.fill(inside, colour);
        self.text(area.x + 10., area.y + 18.5, 13., label);
    }

    /// In points, from the left end of the baseline.
    fn text(&mut self, x: f64, baseline: f64, size: f32, text: &str) {
        let font = FontRef::from_index(FONT, 0).expect("the font is valid");
        let size = size * SCALE as f32;
        let metrics = font.glyph_metrics(&[]).scale(size);
        let mut context = ScaleContext::new();
        let mut scaler = context.builder(font).size(size).build();
        let mut left = x as f32 * SCALE as f32;
        let baseline = (baseline * f64::from(SCALE)) as i32;
        for letter in text.chars() {
            let glyph = font.charmap().map(letter);
            if let Some(image) = Render::new(&[Source::Outline]).render(&mut scaler, glyph) {
                let place = image.placement;
                for (index, alpha) in image.data.iter().enumerate() {
                    let (row, column) = (index as u32 / place.width, index as u32 % place.width);
                    let x = left.round() as i32 + place.left + column as i32;
                    let y = baseline - place.top + row as i32;
                    self.blend(x as u32, y as u32, BLACK, *alpha);
                }
            }
            left += metrics.advance_width(glyph);
        }
    }

    fn blend(&mut self, x: u32, y: u32, colour: [u8; 3], alpha: u8) {
        let at = ((y * WIDTH + x) * 4) as usize;
        for (old, new) in self.pixels[at..at + 3].iter_mut().zip(colour) {
            let (old_part, new_part) = (255 - u32::from(alpha), u32::from(alpha));
            *old = ((u32::from(*old) * old_part + u32::from(new) * new_part) / 255) as u8;
        }
    }
}
