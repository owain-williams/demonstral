//! The sample bundle of the pilot kit, `docs/pilots/sample/sample-bundle`. It is made here from
//! synthetic data, and is not a recording of an app or the result of a pilot.

use demonstral_model::Annotations;

use super::*;

const APP: &str = "Sample Shop";
/// Of the window, in points.
const SIZE: (u32, u32) = (320, 160);
const SCALE: u32 = 2;

fn committed() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/pilots/sample/sample-bundle")
}

fn spot(row: u32) -> Spot {
    let (x, y) = (16, 12 + 40 * row);
    Spot {
        x: x * SCALE,
        y: y * SCALE,
    }
}

/// A made-up window with these texts below each other, under a line that says what it is.
fn window(texts: &[&str]) -> Shot {
    let blank = Pixels {
        width: SIZE.0 * SCALE,
        height: SIZE.1 * SCALE,
        rgba: vec![255; (SIZE.0 * SCALE * SIZE.1 * SCALE * 4) as usize],
    };
    let all = ["SAMPLE: synthetic window"].iter().chain(texts);
    let marks = all.zip(0..).map(|(text, row)| Mark::Label {
        at: spot(row),
        text: (*text).into(),
    });
    let content = Annotations {
        crop: None,
        marks: marks.collect(),
    };
    let mut image = annotate(blank, &content, SCALE.into(), true).unwrap();
    // In grey, so that nothing looks like an annotation.
    for pixel in image.rgba.as_chunks_mut::<4>().0 {
        let [red, green, blue, _] = pixel.map(u32::from);
        let grey = ((red * 3 + green * 6 + blue) / 10) as u8;
        *pixel = [grey, grey, grey, 255];
    }
    let origin = ScreenPoint { x: 0., y: 0. };
    Shot {
        scope: Scope::Window(1),
        width: image.width,
        height: image.height,
        mapping: Mapping {
            origin,
            scale: SCALE.into(),
        },
        window: origin,
        pixels: image.rgba,
    }
}

fn picture(recording: &mut Recording, at_ms: u64, shot: &Shot) -> Image {
    Image::Captured(Screenshot {
        asset: recording.save_shot(shot).unwrap(),
        scope: shot.scope,
        taken_from_ms: at_ms,
        taken_until_ms: at_ms + 20,
        width: shot.width,
        height: shot.height,
        mapping: shot.mapping,
        window: Some(shot.window),
    })
}

fn context() -> WindowContext {
    WindowContext {
        app: Some(APP.into()),
        title: Some(TITLE.into()),
        number: 1,
    }
}

/// The control with this text in this row of the window.
fn control(role: &str, label: &str, shown: &str, row: u32) -> Target {
    let visible = Area {
        x: 0,
        y: 0,
        width: SIZE.0 * SCALE,
        height: SIZE.1 * SCALE,
    };
    let area = label_area(spot(row), shown, visible, SCALE.into());
    let points = |pixels: u32| f64::from(pixels) / f64::from(SCALE);
    Target::Accessibility {
        role: role.into(),
        label: Some(Label {
            text: label.into(),
            source: Some(LabelSource::Title),
        }),
        bounds: Some(Bounds {
            x: points(area.x),
            y: points(area.y),
            width: points(area.width),
            height: points(area.height),
        }),
    }
}

/// A click on a button, with the window before and after it.
fn press(recording: &mut Recording, at_ms: u64, (label, row): (&str, u32), shots: [&Shot; 2]) {
    let before = picture(recording, at_ms - 300, shots[0]);
    let after = picture(recording, at_ms + 600, shots[1]);
    let images = [&before, &after].map(|image| image.screenshot().unwrap().asset);
    let click = Interaction {
        window: context(),
        target: control("AXButton", label, label, row),
        before,
        after,
    };
    let action = Action::Click(Box::new(click));
    recording.append(at_ms, action, images.into()).unwrap();
}

/// Orders printer paper in a shop that does not exist. The click on Help is excluded.
fn sample() -> Fixture {
    let fixture = Fixture::new(|recording| {
        let start = window(&["Printer paper", "Help"]);
        let product = window(&["Quantity: none", "Add to basket"]);
        let filled = window(&["Quantity: 3", "Add to basket"]);
        let basket = window(&["Basket: 3 x Printer paper", "Send order"]);
        let done = window(&["Order received"]);
        press(recording, 2000, ("Help", 2), [&start, &start]);
        press(recording, 5000, ("Printer paper", 1), [&start, &product]);
        let field = FocusedControl {
            window: context(),
            target: control("AXTextField", "Quantity", "Quantity: none", 1),
        };
        let entry = Action::TextEntry(Box::new(field));
        recording.append(8000, entry, vec![]).unwrap();
        press(recording, 12_000, ("Add to basket", 2), [&filled, &basket]);
        press(recording, 20_000, ("Send order", 2), [&basket, &done]);
    });
    fixture.edit(|workflow| {
        workflow.edit_details(|details| {
            details.trigger = Some("The office is running out of printer paper".into());
            details.prerequisites = vec!["The shop is open at its list of products".into()];
            details.limitations = vec![
                "This is a sample made from synthetic data. It is not a recording of a real app \
                 and not a pilot result"
                    .into(),
            ];
            details.success_criterion = Some("The shop shows “Order received”".into());
            details.questions =
                vec!["Who may approve the order if the budget holder is away?".into()];
            details.parameters = vec![Parameter {
                name: "quantity".into(),
                kind: ParameterType::Number,
                is_required: true,
                description: "Number of packs to order".into(),
                example: "3".into(),
                is_example_safe: true,
                ..Parameter::default()
            }];
        });
        let ids: Vec<_> = workflow.steps().iter().map(|step| step.id).collect();
        let [help, product, quantity, add, send] = ids[..] else {
            panic!("the sample has another number of steps");
        };
        workflow.decide(help, Decision::Excluded).unwrap();
        workflow.edit_step(product, |step| {
            step.expected_outcome = Some("The product opens with a field for the quantity".into());
            step.observed_outcome = Some("The product opened with the field “Quantity”".into());
        });
        assert!(workflow.link(quantity, 0));
        workflow.edit_step(quantity, |step| {
            step.expected_outcome = Some("The field shows {{quantity}}".into());
        });
        workflow.edit_step(add, |step| {
            step.expected_outcome = Some("The basket lists the paper with the quantity".into());
            step.branch_notes = vec![BranchNote {
                condition: "The paper is out of stock".into(),
                outcome: "Stop and ask which other paper to order".into(),
            }];
        });
        workflow.edit_step(send, |step| {
            step.expected_outcome = Some("The shop shows “Order received”".into());
            step.approval_gate = Some(ApprovalGate {
                name: "Approve the order".into(),
                instruction: "Show the basket to the budget holder and wait for their approval"
                    .into(),
            });
        });
    });
    fixture.finish_review();
    fixture.edit(|workflow| {
        workflow.set_goal("Sample, not a pilot result: order printer paper for the office");
        assert!(workflow.confirm(true));
    });
    fixture
}

/// The sample is the first bundle that anyone sees, so it has to be sound, clearly labelled, and
/// what this version exports.
#[test]
fn the_sample_of_the_pilot_kit_is_sound_and_up_to_date() {
    let committed = committed();
    assert_sound(&committed);
    let guide = markdown(&committed);
    assert!(guide.starts_with("# Sample, not a pilot result"));
    assert!(guide.contains("This is a sample made from synthetic data"));

    let sample = sample();
    let new = sample.export("bundle").unwrap();
    assert!(!has(&committed, TITLE));
    // Everything but the ID, the version and time in the manifest, and the encoding of images.
    let content = |bundle: &Path| {
        let id = json(bundle, "manifest.json")["workflowId"].clone();
        let id = id.as_str().unwrap().to_owned();
        let files = files(bundle).into_iter().map(move |(path, content)| {
            let is_text = path != "manifest.json" && !path.ends_with(".png");
            let text = is_text.then(|| String::from_utf8(content).unwrap().replace(&id, "ID"));
            (path, text)
        });
        files.collect::<BTreeMap<_, _>>()
    };
    assert_eq!(
        content(&committed),
        content(&new),
        "make it again: cargo test -p demonstral-exporter -- --ignored makes_the_sample"
    );
}

/// The `bundle` folder of every run in the pilot results. A bundle that failed validation is kept
/// as evidence in `bundle-invalid` instead. Any other folder in a run is an error, so that a
/// misspelt name does not go unchecked.
fn bundles_to_check(results: &Path) -> std::result::Result<Vec<PathBuf>, PathBuf> {
    let folders = |path: &Path| {
        let paths = fs::read_dir(path).unwrap().map(|it| it.unwrap().path());
        paths.filter(|path| path.is_dir()).collect::<Vec<_>>()
    };
    let mut bundles = Vec::new();
    for folder in folders(results).iter().flat_map(|run| folders(run)) {
        match folder.file_name().unwrap().to_str() {
            Some("bundle") => bundles.push(folder),
            Some("bundle-invalid") => {}
            _ => return Err(folder),
        }
    }
    Ok(bundles)
}

/// The bundles of the pilots that people ran, in `docs/pilots/results`. There can be none. This
/// checks only the files: whether a recording is real and what an agent understood is for people.
#[test]
fn every_bundle_in_the_pilot_results_is_sound_and_not_the_sample() {
    let sample = json(&committed(), "manifest.json")["workflowId"].clone();
    let results = committed().join("../../results");
    for bundle in bundles_to_check(&results).expect("only bundle and bundle-invalid in a run") {
        println!("{}", bundle.display());
        assert_sound(&bundle);
        assert_ne!(json(&bundle, "manifest.json")["workflowId"], sample);
    }
}

#[test]
fn a_pilot_bundle_that_failed_validation_can_be_kept_but_not_under_another_name() {
    let results = tempfile::tempdir().unwrap();
    let folder = |path: &str| {
        let path = results.path().join(path);
        fs::create_dir_all(&path).unwrap();
        path
    };
    folder("scenario-1-run-1/bundle-invalid");
    assert_eq!(bundles_to_check(results.path()), Ok(vec![]));
    let sound = folder("scenario-1-run-2/bundle");
    assert_eq!(bundles_to_check(results.path()), Ok(vec![sound]));
    let misspelt = folder("scenario-1-run-3/bundel");
    assert_eq!(bundles_to_check(results.path()), Err(misspelt));
}

#[test]
#[ignore = "replaces the sample in docs/pilots"]
fn makes_the_sample() {
    let sample = sample();
    let new = sample.export("bundle").unwrap();
    let committed = committed();
    if committed.exists() {
        fs::remove_dir_all(&committed).unwrap();
    }
    fs::create_dir_all(committed.join("screenshots")).unwrap();
    for (path, content) in files(&new) {
        fs::write(committed.join(path), content).unwrap();
    }
}
