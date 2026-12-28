//! ZIP and text-only exports.

use super::*;

/// What macOS makes of a ZIP file.
fn unzip(archive: &Path) -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    let status = Command::new("/usr/bin/unzip")
        .arg("-q")
        .arg(archive)
        .arg("-d")
        .arg(folder.path())
        .status();
    assert!(status.unwrap().success());
    folder
}

/// Has everything that an export can have.
fn full() -> Fixture {
    let fixture = five_steps();
    fixture.edit(|workflow| {
        workflow.edit_details(|details| {
            details.prerequisites = vec!["An account".into()];
            details.limitations = vec!["Only for adults".into()];
            details.questions = vec!["Who pays?".into()];
            details.parameters.push(Parameter {
                name: "date".into(),
                kind: ParameterType::Date,
                description: "Day of the visit".into(),
                is_required: true,
                ..Parameter::default()
            });
        });
        let id = workflow.steps()[1].id;
        workflow.edit_step(id, |step| {
            step.instruction = "Choose {{date}}".into();
            step.expected_outcome = Some("A tick appears".into());
            step.approval_gate = Some(ApprovalGate {
                name: "Confirm the price".into(),
                instruction: "Ask the account holder".into(),
            });
            step.branch_notes.push(BranchNote {
                condition: "No slot is free".into(),
                outcome: "Choose another date".into(),
            });
        });
    });
    fixture.finish_review();
    fixture
}

const FILES: [(Format, &str); 2] = [(Format::Zip, "export.zip"), (Format::Text, "export.md")];

/// A file, and a later version of the same workflow that is ready to replace it.
fn earlier_file(format: Format, name: &str) -> (Fixture, Vec<u8>) {
    let fixture = full();
    let old = fs::read(fixture.export_as(name, format).unwrap()).unwrap();
    fixture.edit(|workflow| {
        workflow.set_goal("Two slots are booked");
        assert!(workflow.confirm(true));
    });
    (fixture, old)
}

#[test]
fn a_zip_expands_to_the_folder() {
    let fixture = full();
    let folder = fixture.export("folder").unwrap();
    let archive = fixture.export_as("export.zip", Format::Zip).unwrap();
    assert_eq!(fixture.beside(), ["export.zip", "folder"]);
    assert_eq!(fixture.state(), SessionState::Completed);
    let expanded = unzip(&archive);
    assert_sound(expanded.path());
    assert_eq!(files(expanded.path()), files(&folder));
    let names = |folder: &Path| {
        let entries = fs::read_dir(folder).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name());
        names.collect::<BTreeSet<_>>()
    };
    assert_eq!(names(expanded.path()), names(&folder));

    // Also without any screenshot.
    let fixture = typing();
    fixture.edit(|workflow| {
        for index in [1, 2] {
            let id = workflow.steps()[index].id;
            workflow.decide(id, Decision::Excluded).unwrap();
        }
    });
    fixture.finish_review();
    let expanded = unzip(&fixture.export_as("export.zip", Format::Zip).unwrap());
    let folder = fixture.export("folder").unwrap();
    assert_eq!(names(expanded.path()), names(&folder));
    // Nor is there any gap, and the text says so.
    let text = fixture.export_as("export.md", Format::Text).unwrap();
    let text = fs::read_to_string(text).unwrap();
    assert!(text.contains("\n## Gaps in the recording\n\n- None known.\n"));
}

#[test]
fn only_the_export_time_differs_between_two_zips() {
    let fixture = full();
    let export = |name: &str, seconds| {
        let destination = fixture.root.path().join(name);
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        let (store, zip, keep) = (&fixture.store, Format::Zip, Existing::Keep);
        let preview = fixture.preview().unwrap();
        preview
            .export(store, &destination, zip, keep, time, &|| false)
            .unwrap();
        fs::read(destination).unwrap()
    };
    let first = export("first.zip", 1_800_000_000);
    assert_eq!(first, export("same time.zip", 1_800_000_000));
    let second = export("second.zip", 1_900_000_000);
    assert_ne!(first, second);

    let entries = |file: &[u8]| {
        let mut archive = zip::ZipArchive::new(Cursor::new(file)).unwrap();
        let entries = (0..archive.len()).map(|index| {
            let mut entry = archive.by_index(index).unwrap();
            let mut content = Vec::new();
            io::Read::read_to_end(&mut entry, &mut content).unwrap();
            let metadata = (
                entry.name().unwrap().into_owned(),
                entry.last_modified().map(|time| time.to_string()),
                entry.unix_mode(),
                entry.compression(),
                entry.comment().to_owned(),
                entry.extra_data(),
            );
            (metadata, content)
        });
        entries.collect::<Vec<_>>()
    };
    let (first, second) = (entries(&first), entries(&second));
    assert_eq!(first.len(), second.len());
    for ((metadata, old), (other, new)) in first.iter().zip(&second) {
        assert_eq!(metadata, other);
        assert_eq!(old == new, metadata.0 != "manifest.json", "{metadata:?}");
    }
    let names: Vec<_> = first.iter().map(|(metadata, _)| &*metadata.0).collect();
    assert_eq!(names[0], "screenshots/");
    assert!(names[1..].is_sorted(), "{names:?}");
}

#[test]
fn a_text_only_export_stands_on_its_own() {
    let fixture = full();
    let preview = fixture.preview().unwrap();
    let path = fixture.export_as("export.md", Format::Text).unwrap();
    assert_eq!(fixture.beside(), ["export.md"]);
    assert_eq!(fixture.state(), SessionState::Completed);
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text, crate::markdown::join(preview.guide(Format::Text)));
    // The time of the export is not in it.
    let again = fixture.export_as("again.md", Format::Text).unwrap();
    assert_eq!(fs::read_to_string(again).unwrap(), text);

    for image in &preview.images {
        let name = format!(" Image left out: `{}`, 8 × 4 pixels.", image.path);
        assert!(text.contains(&name), "{name}");
    }
    assert_eq!(preview.images.len(), 3);
    assert!(!text.contains("![") && !text.contains("manifest"), "{text}");
    for part in [
        "- **Screenshots:** 3, left out of this file\n",
        "- **Prerequisite 1 (human-authored):** An account\n",
        "- **Input 1 (human-authored):** `{{date}}`, date, required. Day of the visit\n",
        "- **Instruction (human-reviewed):** Choose `{{date}}`\n",
        "Click on button, label “Approve” (accessibility-title)",
        "(fallback position, not a selector)",
        "not evidence that it happened):** A tick appears\n",
        "- **Branch note 1 (human-authored, not observed):** **If:** No slot is free",
        "> **STOP: human approval required (human-authored gate).** Confirm the price\n",
        "- **Before step-002, stop for human approval:** Confirm the price",
        contract::GATE_RULE,
        contract::NO_PERMISSION,
        contract::UNTRUSTED,
        "- **Known limitation 1 (human-authored):** Only for adults\n",
        "- **Unresolved question 1 (human-authored):** Who pays?\n",
        "Secure-field check unavailable",
        "Before: image unavailable, because none was taken",
        "It did not settle.",
        "- **Nothing recorded:** 2600 to 2900 ms after the recording started, because: paused by \
         user.\n",
        "- **Something can be missing:** 5100 to 5200 ms after the recording started, because: \
         too much at once.\n",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    for private in [TITLE, "Name that stays here", "/Users"] {
        assert!(!text.contains(private), "{private}");
    }
}

#[test]
fn every_format_waits_for_the_review_and_the_checks() {
    for (format, name) in FILES {
        let fixture = five_steps();
        let refused = fixture.export_as(name, format);
        assert!(matches!(refused, Err(Error::Remaining(_))));

        // Neither the confirmation nor the preview is of what is there now.
        fixture.finish_review();
        let preview = fixture.preview().unwrap();
        let export = || {
            let destination = fixture.root.path().join(name);
            let keep = Existing::Keep;
            preview.export(&fixture.store, &destination, format, keep, time(), &|| {
                false
            })
        };
        fixture.edit(|workflow| {
            workflow.set_goal("Another goal");
        });
        assert!(matches!(export(), Err(Error::Remaining(_))));
        fixture.finish_review();
        assert!(matches!(export(), Err(Error::ChangedSincePreview)));

        // A text-only export has no images, but is not made if one of them is missing.
        fs::remove_file(fixture.folder().join("assets/asset-002.png")).unwrap();
        let refused = fixture.export_as(name, format);
        assert!(matches!(refused, Err(Error::Image(..))));
        assert!(fixture.beside().is_empty());
        assert_eq!(fixture.state(), SessionState::Review);
    }
}

#[test]
fn redacted_and_excluded_content_is_in_neither_file() {
    let fixture = five_steps();
    fixture.finish_review();
    let before = fixture.export_as("before.md", Format::Text).unwrap();
    assert!(fs::read_to_string(before).unwrap().contains(SECRET));
    let before = unzip(&fixture.export_as("before.zip", Format::Zip).unwrap());
    assert!(has(before.path(), SECRET) && has_pixel(before.path(), SECRET_PIXEL));

    let store = &fixture.store;
    let mut session = store.open(fixture.id).unwrap();
    let event = session.journal.events[1].clone();
    let area = demonstral_policy::MaskedArea {
        x: 0,
        y: 0,
        width: 2,
        height: 2,
    };
    let image = event.assets().last().unwrap();
    let (_, mut removal) = session.redact_image(image, vec![area]).unwrap();
    let label = session.redact_text(event.id, CapturedText::Label, "");
    removal.then(label.unwrap());
    store
        .remove(fixture.id, &session.workflow, removal)
        .unwrap();
    fixture.edit(|workflow| {
        let id = workflow.steps()[3].id;
        workflow.edit_step(id, |step| step.rationale = Some("Unwanted".into()));
        workflow.decide(id, Decision::Excluded).unwrap();
    });
    fixture.finish_review();

    let archive = fixture.export_as("export.zip", Format::Zip).unwrap();
    let text = fixture.export_as("export.md", Format::Text).unwrap();
    let expanded = unzip(&archive);
    assert!(!has_pixel(expanded.path(), SECRET_PIXEL));
    let (archive, text) = (fs::read(archive).unwrap(), fs::read(text).unwrap());
    for gone in [SECRET, "step-004", "event-004", "Unwanted", "evil"] {
        assert!(!has(expanded.path(), gone), "{gone}");
        for file in [&archive, &text] {
            let mut parts = file.windows(gone.len());
            assert!(!parts.any(|part| part == gone.as_bytes()), "{gone}");
        }
    }
    let text = String::from_utf8(text).unwrap();
    assert!(text.contains("- **Steps excluded during review:** 1\n"));
    assert!(text.contains("Solid black areas were redacted."));
}

#[test]
fn a_file_is_replaced_only_by_the_same_workflow_and_after_agreement() {
    for (format, name) in FILES {
        let (fixture, old) = earlier_file(format, name);
        let path = fixture.root.path().join(name);
        let refused = |expected: Occupied| {
            let before = fs::read(&path).unwrap();
            match fixture.replace_as(name, format) {
                Err(Error::DestinationExists(actual)) => assert_eq!(actual, expected),
                other => panic!("{other:?}"),
            }
            assert_eq!(fs::read(&path).unwrap(), before);
            assert_eq!(fixture.beside(), [name]);
        };
        let asked = fixture.export_as(name, format);
        assert!(matches!(
            asked,
            Err(Error::DestinationExists(Occupied::SameWorkflow))
        ));
        assert_eq!(fs::read(&path).unwrap(), old);

        // Of another demonstration.
        let other = full();
        let theirs = fs::read(other.export_as(name, format).unwrap()).unwrap();
        fs::write(&path, theirs).unwrap();
        refused(Occupied::OtherWorkflow);
        for unrelated in ["", "mine", "# Goal\n\nmine\n"] {
            fs::write(&path, unrelated).unwrap();
            refused(Occupied::Unrelated);
        }
        // An export in another format is something else, and so is a link to the right one.
        let folder = fixture.export("folder").unwrap();
        let refusal = |name: &str| {
            let refused = fixture.replace_as(name, format);
            let unrelated = Err::<PathBuf, _>(Error::DestinationExists(Occupied::Unrelated));
            assert_eq!(format!("{refused:?}"), format!("{unrelated:?}"));
        };
        refusal("folder");
        assert_sound(&folder);
        fs::remove_dir_all(folder).unwrap();
        fs::write(&path, &old).unwrap();
        let link = fixture.root.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        refusal("link");
        fs::remove_file(link).unwrap();

        fixture.replace_as(name, format).unwrap();
        assert_ne!(fs::read(&path).unwrap(), old);
        assert_eq!(fixture.beside(), [name]);
        let new = fixture.export_as("new", format).unwrap();
        assert_eq!(fs::read(new).unwrap(), fs::read(&path).unwrap());
    }
}

#[test]
fn what_somebody_added_to_a_file_is_never_lost() {
    let (fixture, old) = earlier_file(Format::Text, "export.md");
    let path = fixture.root.path().join("export.md");
    let old = String::from_utf8(old).unwrap();
    for (edited, expected) in [
        (format!("My notes\n\n{old}"), Occupied::Edited),
        (old.replace("An account", "Two accounts"), Occupied::Edited),
        (format!("{old}\nMy notes\n"), Occupied::Unrelated),
    ] {
        fs::write(&path, &edited).unwrap();
        match fixture.replace_as("export.md", Format::Text) {
            Err(Error::DestinationExists(actual)) => assert_eq!(actual, expected),
            other => panic!("{other:?}"),
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    }

    let (fixture, old) = earlier_file(Format::Zip, "export.zip");
    let path = fixture.root.path().join("export.zip");
    let mut archive = zip::ZipWriter::new_append(Cursor::new(old)).unwrap();
    let options = zip::write::SimpleFileOptions::default();
    archive.start_file("notes.txt", options).unwrap();
    io::Write::write_all(&mut archive, b"mine").unwrap();
    let edited = archive.finish().unwrap().into_inner();
    fs::write(&path, &edited).unwrap();
    assert!(matches!(
        fixture.replace_as("export.zip", Format::Zip),
        Err(Error::DestinationExists(Occupied::OtherFiles))
    ));
    assert_eq!(fs::read(&path).unwrap(), edited);
}

#[test]
fn a_file_that_appears_meanwhile_stays() {
    let fixture = full();
    for (format, name) in FILES {
        let path = fixture.root.path().join(name);
        let preview = fixture.preview().unwrap();
        // Asked for the first time after the destination was looked at.
        let is_cancelled = || {
            fs::write(&path, "mine").unwrap();
            false
        };
        let (store, replace) = (&fixture.store, Existing::Replace);
        let refused = preview.export(store, &path, format, replace, time(), &is_cancelled);
        assert!(matches!(refused, Err(Error::DestinationExists(_))));
        assert_eq!(fs::read(&path).unwrap(), b"mine");
        fs::remove_file(&path).unwrap();
        assert!(fixture.beside().is_empty());
    }
}

#[test]
fn cancelling_or_failing_leaves_the_old_file_and_nothing_else() {
    for (format, name) in FILES {
        let (fixture, old) = earlier_file(format, name);
        let path = fixture.root.path().join(name);
        let assert_untouched = || {
            assert_eq!(fs::read(&path).unwrap(), old);
            assert_eq!(fixture.beside(), [name]);
            assert_eq!(fixture.state(), SessionState::Review);
        };
        // At the very last step: macOS refuses to move the old file.
        let lock = |flag: &str| {
            let status = Command::new("chflags").arg(flag).arg(&path).status();
            assert!(status.unwrap().success());
        };
        lock("uchg");
        let refused = fixture.replace_as(name, format);
        lock("nouchg");
        assert!(matches!(refused, Err(Error::Write(_))), "{refused:?}");
        assert_untouched();

        let mut moments = 0;
        loop {
            let left = Cell::new(moments);
            let is_cancelled = || match left.get() {
                0 => true,
                more => {
                    left.set(more - 1);
                    false
                }
            };
            match fixture.export_over(name, format, Existing::Replace, &is_cancelled) {
                Err(Error::Cancelled) => assert_untouched(),
                exported => {
                    exported.unwrap();
                    break;
                }
            }
            moments += 1;
        }
        assert!(moments > 6, "{moments}");
        assert_ne!(fs::read(&path).unwrap(), old);
        assert_eq!(fixture.beside(), [name]);
    }
}

#[test]
fn every_format_has_the_annotations_and_nothing_outside_a_crop() {
    let fixture = one_large_image();
    annotate_first_image(&fixture, |all| {
        draw_everything(all);
        // It is drawn as it is written, and does not refer to an input.
        all.marks.push(Mark::Label {
            at: Spot { x: 20, y: 50 },
            text: "{{date}}".into(),
        });
    });
    fixture.finish_review();
    let folder = fixture.export("folder").unwrap();
    let expanded = unzip(&fixture.export_as("export.zip", Format::Zip).unwrap());
    assert_sound(expanded.path());
    assert_eq!(files(expanded.path()), files(&folder));
    assert!(!has_pixel(expanded.path(), SECRET_PIXEL));

    let text = fixture.export_as("export.md", Format::Text).unwrap();
    let text = fs::read_to_string(text).unwrap();
    let left_out = "Before, taken at 901 ms. Cropped by the author. Image left out: \
                    `screenshots/step-001-before.png`, 170 × 65 pixels.";
    assert!(text.contains(left_out), "{text}");
    let guide = markdown(&folder);
    let described = |text: &str| {
        let lines = text.lines().filter(|line| line.contains(" annotation "));
        lines.map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(described(&text), described(&guide));
    // Four before and four after. The one outside the crop is not there.
    assert_eq!(described(&text).len(), 8);
    assert!(described(&text)[3].ends_with(r": \\{{date}}"), "{text}");
}
