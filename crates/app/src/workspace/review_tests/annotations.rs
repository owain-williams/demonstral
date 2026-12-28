//! Annotating images, from the first click to the exported file.

use demonstral_model::{Annotations, Area, AssetId, Kind, Mark, Spot};

use super::*;

/// Of the image from before the first click.
fn first(fixture: &Fixture) -> Annotations {
    of(fixture, 1)
}

fn of(fixture: &Fixture, image: u64) -> Annotations {
    let workflow = fixture.workflow();
    workflow
        .annotations(AssetId(image))
        .cloned()
        .unwrap_or_default()
}

fn highlight(mark: &Mark) -> Area {
    match mark {
        Mark::Highlight(area) => *area,
        mark => panic!("{mark:?}"),
    }
}

fn arrow(mark: &Mark) -> (Spot, Spot) {
    match mark {
        Mark::Arrow { from, to } => (*from, *to),
        mark => panic!("{mark:?}"),
    }
}

/// The size and colours of an image as it is on screen.
fn shown(
    image: u64,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> (u32, u32, Vec<u8>) {
    workspace.read_with(cx, |workspace, cx| {
        let review = workspace.review(cx).unwrap();
        review.read(cx).shown_pixels(image).unwrap()
    })
}

fn open_file(path: &Path) -> (u32, u32, Vec<u8>) {
    let image = image::open(path).unwrap().into_rgba8();
    (image.width(), image.height(), image.into_raw())
}

#[gpui::test]
fn every_kind_is_added_moved_resized_and_removed_with_the_pointer(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let journal = fixture.journal();
    let captured = fs::read(fixture.dir().join("assets/asset-001.png")).unwrap();
    let (_, cx) = fixture.open(cx);
    click("annotate-before", cx);
    assert!(!is_shown("image-after", cx) && !is_shown("redact-before", cx));
    assert!(!is_shown("remove-annotation", cx));

    click("add-highlight", cx);
    drag("annotation-0", (0.5, 0.5), (-0.5, -1.5), cx);
    drag("annotation-0-bottom-right", (0.5, 0.5), (1.5, 1.5), cx);
    click("add-arrow", cx);
    drag("annotation-1-tip", (0.5, 0.5), (-4., 2.5), cx);
    click("add-label", cx);
    // The field has the focus already.
    cx.simulate_input("Press here");
    drag("annotation-2", (0.5, 0.5), (0.5, 3.5), cx);
    wait_for_save(cx);
    let all = first(&fixture);
    let [marked, pointer, label] = &all.marks[..] else {
        panic!("{all:?}")
    };
    // It was added at 140, 120 with a size of 120 by 45.
    let area = highlight(marked);
    // The image on screen begins at a whole point, so this can be one off.
    assert!(
        area.x.abs_diff(20) < 2 && area.y.abs_diff(30) < 2,
        "{area:?}"
    );
    assert!(area.width > 125 && area.height > 50, "{area:?}");
    let (from, to) = arrow(pointer);
    assert_eq!(from, Spot { x: 160, y: 135 });
    assert!(to.x < 280 && to.y > 180, "{to:?}");
    assert!(matches!(label, Mark::Label { at, text } if at.y > 200 && text == "Press here"));

    // Other text for the label, after something else was selected.
    click("annotation-0", cx);
    assert!(!is_shown("field-label", cx));
    drag("annotation-2", (0.5, 0.5), (0.5, 0.5), cx);
    write("field-label", "Or here", cx);
    click("crop", cx);
    let [left, top, width, height] = super::area("annotation-crop", cx);
    assert_near([left, top, width, height], [0.1, 0.1, 0.8, 0.8]);
    drag("annotation-crop-top-left", (0.5, 0.5), (-1., -1.), cx);
    wait_for_save(cx);
    let all = first(&fixture);
    let crop = all.crop.unwrap();
    assert!(
        crop.x < 40 && crop.y < 30 && crop.right() == 360,
        "{crop:?}"
    );
    assert!(all.texts().eq(["Or here"]));

    // Too small to be seen, so it keeps the last size that was not.
    drag("annotation-crop-top-left", (0.5, 0.5), (500., 500.), cx);
    wait_for_save(cx);
    assert!(first(&fixture).crop.unwrap().width >= 24);

    for (annotation, left) in [("annotation-2", 2), ("annotation-0", 1)] {
        drag(annotation, (0.5, 0.5), (0.5, 0.5), cx);
        click("remove-annotation", cx);
        wait_for_save(cx);
        assert_eq!(first(&fixture).marks.len(), left);
    }
    click("crop", cx);
    click("remove-annotation", cx);
    // Nothing else goes with it.
    assert!(!is_shown("remove-annotation", cx));
    drag("annotation-0", (0.5, 0.5), (0.5, 0.5), cx);
    click("remove-annotation", cx);
    wait_for_save(cx);
    assert!(first(&fixture).is_empty());
    assert!(!is_shown("remove-annotation", cx));
    click("annotated", cx);
    assert!(is_shown("image-after", cx) && is_shown("redact-before", cx));

    assert_eq!(fixture.journal(), journal);
    let file = fs::read(fixture.dir().join("assets/asset-001.png")).unwrap();
    assert_eq!(file, captured);
}

#[gpui::test]
fn annotations_can_be_placed_with_the_keyboard(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (workspace, cx) = fixture.open(cx);
    click("annotate-before", cx);
    click("add-highlight", cx);
    let steps = |cx: &mut VisualTestContext| {
        for key in ["left", "down", "shift-right", "shift-up"] {
            press(key, cx);
        }
        wait_for_save(cx);
    };
    steps(cx);
    // Four points each.
    let expected = Area {
        x: 136,
        y: 124,
        width: 124,
        height: 41,
    };
    assert_eq!(highlight(&first(&fixture).marks[0]), expected);
    click("add-arrow", cx);
    steps(cx);
    let expected = (Spot { x: 156, y: 139 }, Spot { x: 280, y: 180 });
    assert_eq!(arrow(&first(&fixture).marks[1]), expected);
    click("crop", cx);
    steps(cx);
    let expected = Area {
        x: 36,
        y: 34,
        width: 324,
        height: 236,
    };
    assert_eq!(first(&fixture).crop, Some(expected));

    // From one to the next.
    press("tab", cx);
    press("delete", cx);
    wait_for_save(cx);
    let all = first(&fixture);
    assert!(all.marks.len() == 1 && all.crop.is_some());

    // Ends annotating, instead of going back to the library.
    press("escape", cx);
    assert!(is_shown("annotate-after", cx));
    let is_open = |workspace: &Workspace| matches!(workspace.screen, Screen::Session(_));
    assert!(workspace.read_with(cx, |workspace, _| is_open(workspace)));
}

#[gpui::test]
fn annotations_can_be_edited_after_a_restart(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, window) = fixture.open(cx);
    click("annotate-before", window);
    click("add-label", window);
    window.simulate_input("Here");
    click("add-highlight", window);
    // Leaving saves without waiting for the delay.
    click("back", window);

    let mut restarted = cx.new_app();
    let (_, cx) = fixture.open(&mut restarted);
    click("annotate-before", cx);
    drag("annotation-0", (0.5, 0.5), (0.5, 1.5), cx);
    write("field-label", "There", cx);
    drag("annotation-1", (0.5, 0.5), (0.5, 0.5), cx);
    press("delete", cx);
    wait_for_save(cx);
    let all = first(&fixture);
    assert!(all.texts().eq(["There"]) && all.marks.len() == 1);
}

#[gpui::test]
fn annotation_changes_are_undone_and_redone(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    let mut versions = vec![first(&fixture)];
    click("annotate-before", cx);
    let mut done = |cx: &mut VisualTestContext| {
        wait_for_save(cx);
        let now = first(&fixture);
        assert_ne!(versions.last(), Some(&now));
        versions.push(now);
    };
    click("add-highlight", cx);
    done(cx);
    drag("annotation-0", (0.5, 0.5), (0.1, 0.1), cx);
    done(cx);
    for _ in 0..3 {
        press("left", cx);
    }
    done(cx);
    click("add-label", cx);
    done(cx);
    cx.simulate_input("Here");
    done(cx);
    click("crop", cx);
    done(cx);
    click("remove-annotation", cx);
    done(cx);

    // It stays possible to see and change them meanwhile.
    for expected in versions.iter().rev().skip(1) {
        press("cmd-z", cx);
        wait_for_save(cx);
        assert_eq!(first(&fixture), *expected);
        assert!(is_shown("add-highlight", cx));
    }
    assert!(!is_shown("undo", cx) && is_shown("redo", cx));
    for (index, expected) in versions.iter().enumerate().skip(1) {
        if index % 2 == 0 {
            press("cmd-shift-z", cx);
        } else {
            click("redo", cx);
        }
        wait_for_save(cx);
        assert_eq!(first(&fixture), *expected);
    }
    assert!(!is_shown("redo", cx));
    // The field shows what was typed.
    drag("annotation-1", (0.5, 0.5), (0.5, 0.5), cx);
    click("field-label", cx);
    press("end", cx);
    cx.simulate_input("!");
    wait_for_save(cx);
    assert!(first(&fixture).texts().eq(["Here!"]));

    // Another change takes the place of what was undone.
    press("cmd-z", cx);
    assert!(is_shown("redo", cx));
    click("add-arrow", cx);
    assert!(!is_shown("redo", cx));
}

#[gpui::test]
fn annotating_reopens_every_step_with_the_image_and_stops_the_export(cx: &mut TestAppContext) {
    use Decision::{NeedsReview, Reviewed};
    let fixture = sharing_clicks();
    let (_, cx) = fixture.open(cx);
    ready_to_export(&fixture, cx);
    assert!(is_shown("export-to", cx));
    press("escape", cx);
    wait_for_save(cx);
    assert_eq!(fixture.decisions(), [Reviewed; 3]);

    // The image from after the first click is also the one from before the second.
    click("step-0", cx);
    click("annotate-after", cx);
    wait_for_save(cx);
    assert_eq!(fixture.decisions(), [Reviewed; 3]);
    click("add-label", cx);
    wait_for_save(cx);
    assert_eq!(fixture.decisions(), [NeedsReview, NeedsReview, Reviewed]);

    // Not before it is finished and seen as it will be exported.
    assert!(!is_shown("mark-reviewed", cx) && is_shown("blank-label", cx));
    click("annotated", cx);
    assert!(!is_shown("mark-reviewed", cx));
    click("annotate-after", cx);
    drag("annotation-0", (0.5, 0.5), (0.5, 0.5), cx);
    write("field-label", "Here \u{1F600}", cx);
    assert!(!is_shown("mark-reviewed", cx) && !is_shown("blank-label", cx));
    assert!(is_shown("unknown-letters", cx));
    write("field-label", "Here", cx);
    click("open-export", cx);
    assert!(!is_shown("export-to", cx));
    press("escape", cx);
    click("mark-reviewed", cx);

    // Every kind of change does it again, also undoing one.
    let changes: [fn(&mut VisualTestContext); 4] = [
        |cx| press("cmd-z", cx),
        |cx| press("cmd-shift-z", cx),
        |cx| {
            click("annotate-after", cx);
            drag("annotation-0", (0.5, 0.5), (0.5, 2.5), cx);
            click("annotated", cx);
        },
        |cx| {
            click("annotate-after", cx);
            click("crop", cx);
            press("delete", cx);
            click("annotated", cx);
        },
    ];
    for change in changes {
        change(cx);
        wait_for_save(cx);
        assert_eq!(fixture.decisions()[0], NeedsReview);
        // Undoing the text of the label leaves one without any.
        if is_shown("mark-reviewed", cx) {
            click("mark-reviewed", cx);
        }
    }
}

#[gpui::test]
fn the_exported_image_is_the_one_that_was_reviewed(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (workspace, cx) = fixture.open(cx);
    let captured = shown(1, &workspace, cx);
    let target = cx.debug_bounds("highlight").unwrap();
    let image = cx.debug_bounds("image-before").unwrap();
    let distance = (target.left() - image.left()) / image.size.width * 400.;
    click("annotate-before", cx);
    click("add-highlight", cx);
    click("add-arrow", cx);
    click("add-label", cx);
    cx.simulate_input("Press here");
    click("crop", cx);
    // While annotating, all of it is there.
    let (width, height, _) = shown(1, &workspace, cx);
    assert_eq!((width, height), (400, 300));
    click("annotated", cx);
    let reviewed = shown(1, &workspace, cx);
    assert_eq!((reviewed.0, reviewed.1), (320, 240));
    assert_ne!(reviewed.2, captured.2);
    // The target is still marked where it is.
    let target = cx.debug_bounds("highlight").unwrap();
    let image = cx.debug_bounds("image-before").unwrap();
    let cropped = (target.left() - image.left()) / image.size.width * 320.;
    assert!((distance - 40. - cropped).abs() < 1.5);

    ready_to_export(&fixture, cx);
    let outside = tempfile::tempdir().unwrap();
    let bundle = outside.path().join("bundle");
    export_to(&bundle, cx);
    assert!(is_shown("exported", cx));
    let exported = open_file(&bundle.join("screenshots/step-001-before.png"));
    assert!(exported == reviewed);
    let guide = fs::read_to_string(bundle.join("workflow.md")).unwrap();
    assert!(guide.contains("human-authored, not part of the screen"));
    assert!(guide.contains("Press here"));
}

#[gpui::test]
fn a_redaction_after_annotating_leaves_the_annotations_in_place(cx: &mut TestAppContext) {
    let fixture = sharing_clicks();
    let (workspace, cx) = fixture.open(cx);
    click("annotate-before", cx);
    click("add-label", cx);
    cx.simulate_input("Press here");
    click("crop", cx);
    click("annotated", cx);
    let annotations = {
        wait_for_save(cx);
        first(&fixture)
    };
    let reviewed = shown(1, &workspace, cx);

    // Marked on all of the captured image, also outside the crop.
    click("redact-before", cx);
    assert_eq!(shown(1, &workspace, cx).0, 400);
    drag("image-before", (0.05, 0.05), (0.2, 0.2), cx);
    click("apply-redaction", cx);
    cx.simulate_prompt_answer("Apply redaction");
    cx.run_until_parked();
    wait_for_save(cx);
    let files = ["asset-002.png", "asset-003.png", "asset-004.png"];
    assert_eq!(assets(&fixture), files);
    assert!(first(&fixture).is_empty());
    assert_eq!(of(&fixture, 4), annotations);

    let redacted = shown(4, &workspace, cx);
    assert_eq!((redacted.0, redacted.1), (320, 240));
    let pixels = redacted.2.chunks(4).zip(reviewed.2.chunks(4));
    for (index, (after, before)) in pixels.enumerate() {
        // The crop begins at 40, 30.
        let (x, y) = (index as u32 % 320, index as u32 / 320);
        if x < 39 && y < 29 {
            assert_eq!(after, [0, 0, 0, 255], "{x}, {y}");
        } else if x > 41 || y > 31 {
            assert_eq!(after, before, "{x}, {y}");
        }
    }
    // It can go on being annotated, and undoing that brings back nothing of the original.
    for _ in 0..5 {
        press("cmd-z", cx);
    }
    wait_for_save(cx);
    assert!(of(&fixture, 4).is_empty() && first(&fixture).is_empty());
    assert_eq!(assets(&fixture), files);
}

/// A click whose first image is cropped to the least height there can be, 24 points.
fn cropped_to_a_row(scale: u32) -> Fixture {
    let fixture = Fixture::new(|recording| {
        let origin = ScreenPoint { x: 0., y: 0. };
        click_button(recording, 1000, origin, scale.into());
    });
    let crop = Area {
        x: 100 * scale,
        y: 100 * scale,
        width: 200 * scale,
        height: 24 * scale,
    };
    let mut session = fixture.store.open(fixture.id).unwrap();
    let cropped = session.annotate(AssetId(1), Kind::Annotation, None, |all| {
        all.crop = Some(crop);
    });
    assert!(cropped);
    let workflow = &session.workflow;
    fixture.store.save_workflow(fixture.id, workflow).unwrap();
    fixture
}

#[gpui::test]
fn a_highlight_in_the_smallest_crop_can_be_moved(cx: &mut TestAppContext) {
    for scale in [1, 2] {
        let fixture = cropped_to_a_row(scale);
        let mut cx = cx.new_app();
        let (_, cx) = fixture.open(&mut cx);
        click("annotate-before", cx);
        click("add-highlight", cx);
        wait_for_save(cx);
        let added = highlight(&first(&fixture).marks[0]);
        press("left", cx);
        press("up", cx);
        wait_for_save(cx);
        let expected = Area {
            x: added.x - 4 * scale,
            y: added.y - 4 * scale,
            ..added
        };
        assert_eq!(highlight(&first(&fixture).marks[0]), expected);
        drag("annotation-0", (0.5, 0.5), (1., 0.5), cx);
        wait_for_save(cx);
        let dragged = highlight(&first(&fixture).marks[0]);
        assert!(dragged.x > expected.x && dragged.width == added.width);
    }
}

#[gpui::test]
fn a_label_that_would_be_cut_off_cannot_be_reviewed(cx: &mut TestAppContext) {
    for scale in [1, 2] {
        let fixture = cropped_to_a_row(scale);
        let mut cx = cx.new_app();
        let (_, cx) = fixture.open(&mut cx);
        assert!(is_shown("mark-reviewed", cx));
        click("annotate-before", cx);
        click("add-label", cx);
        assert!(!is_shown("cut-label", cx));
        cx.simulate_input("Here");
        cx.run_until_parked();
        assert!(is_shown("cut-label", cx));
        click("annotated", cx);
        assert!(!is_shown("mark-reviewed", cx));

        // A line needs 28 points.
        click("annotate-before", cx);
        click("crop", cx);
        press("shift-down", cx);
        assert!(!is_shown("cut-label", cx));
        click("annotated", cx);
        assert!(is_shown("mark-reviewed", cx));
    }
}
