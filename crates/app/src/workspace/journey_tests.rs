//! One synthetic journey from recording to export, in which every text and place is unique, to show
//! where each of them ends up: never in a log, and in an export only if it was reviewed for it.

use std::{
    env,
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    thread,
};

use demonstral_engine::{
    Bounds, Image, Label, LabelSource, NoImage, ScreenArea, ScreenPoint, Target,
};
use demonstral_platform::{Focused, Found};
use demonstral_policy::{Focus, Surroundings, WindowOwnership};
use demonstral_storage::SessionStore;
use gpui::{
    TestAppContext, VisualTestContext,
    http_client::{AsyncBody, FakeHttpClient, Request, Response},
    size,
};

use super::{
    recording_tests::Test,
    review_tests::{
        Fixture, drag, export_to, is_shown, record_click, review_for_export, wait_for_save, write,
    },
    tests::{click, start},
    *,
};
use crate::{diagnostics, system::fake::window};

/// Everything reviewed for the export. Letters and digits only, so that no format changes them.
const EXPORTED: [&str; 18] = [
    "mk7app",
    "mk7keptlabel",
    "mk7fieldlabel",
    KEPT_PLACE,
    "mk7goal",
    "mk7title",
    "mk7instruction",
    "mk7rationale",
    "mk7expected",
    "mk7observed",
    "mk7gate",
    "mk7ask",
    "mk7branch",
    "mk7otherwise",
    "mk7question",
    "mk7annotation",
    "mk7parameter",
    "mk7description",
];

/// Everything that no export may have.
const PRIVATE: [&str; 20] = [
    "mk7session",
    "mk7window",
    "mk7pausedlabel",
    PAUSED_PLACE,
    "mk7awaylabel",
    AWAY_PLACE,
    "mk7securelabel",
    SECURE_PLACE,
    "mk7excludedlabel",
    EXCLUDED_PLACE,
    "mk7excludedtext",
    "mk7excludednote",
    "mk7deletedlabel",
    DELETED_PLACE,
    "mk7deletedtext",
    "mk7redactedlabel",
    "mk7redactedannotation",
    "mk7unsaved",
    "mk7damaged",
    "mk7panic",
];

/// What was clicked while nothing was recorded.
const BREAKS: [&str; 6] = [
    "mk7pausedlabel",
    PAUSED_PLACE,
    "mk7awaylabel",
    AWAY_PLACE,
    "mk7securelabel",
    SECURE_PLACE,
];

/// Left edges of controls, in points. Far out, so that no time, size or hash has the same digits.
const KEPT_PLACE: &str = "7310071";
const EXCLUDED_PLACE: &str = "7310083";
const DELETED_PLACE: &str = "7310097";
const REDACTED_PLACE: &str = "7310103";
const PAUSED_PLACE: &str = "7310113";
const AWAY_PLACE: &str = "7310127";
const SECURE_PLACE: &str = "7310131";

/// What the window shows during each part, as the red of its only colour.
const KEPT: u8 = 41;
const EXCLUDED: u8 = 61;
const DELETED: u8 = 81;
const REDACTED: u8 = 101;
const PAUSED: u8 = 121;
const AWAY: u8 = 141;
const SECURE: u8 = 161;

/// Steps that are neither excluded nor deleted.
const INCLUDED: usize = 3;

/// Set for the run whose output is searched.
const LOGGED: &str = "DEMONSTRAL_TEST_LOGGED";
const LOG_CONTROL: &str = "mk7logworks";

fn control(label: &str, place: &str) -> Found {
    let area = ScreenArea {
        origin: ScreenPoint { x: 1., y: 50. },
        width: 400.,
        height: 300.,
    };
    Found::Inside {
        window: 1,
        title: Some("mk7window".into()),
        target: Target::Accessibility {
            role: "AXButton".into(),
            label: Some(Label {
                text: label.into(),
                source: Some(LabelSource::Title),
            }),
            bounds: Some(Bounds {
                x: place.parse().unwrap(),
                y: 40.,
                width: 60.,
                height: 30.,
            }),
        },
        place: demonstral_engine::Place {
            window: area,
            began_in: area,
        },
    }
}

/// Clicks a control while the window shows a colour, and waits until that is saved.
fn step(test: &Test, label: &str, place: &str, shows: u8) {
    test.mac.state().shows = shows;
    test.wait(1200);
    assert!(test.press(control(label, place)));
    test.wait(2500);
}

/// Clicks a control that must not be looked at.
fn unseen(test: &Test, label: &str, place: &str, shows: u8) {
    test.mac.state().shows = shows;
    test.wait(1200);
    assert!(!test.press(control(label, place)));
    test.wait(1200);
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

fn record(cx: &mut TestAppContext) -> Test {
    let chosen = window(1, "com.example.mk7", "mk7app", "mk7window");
    let mut test = Test::ready_for("mk7session", chosen, cx);
    test.mac.state().size = (400, 240);
    test.click("start");
    step(&test, "mk7keptlabel", KEPT_PLACE, KEPT);
    step(&test, "mk7excludedlabel", EXCLUDED_PLACE, EXCLUDED);
    step(&test, "mk7deletedlabel", DELETED_PLACE, DELETED);
    step(&test, "mk7redactedlabel", REDACTED_PLACE, REDACTED);

    test.click("pause");
    unseen(&test, "mk7pausedlabel", PAUSED_PLACE, PAUSED);
    test.mac.state().shows = KEPT;
    test.click("resume");
    for (surroundings, label, place, shows) in [
        (
            Surroundings {
                active: WindowOwnership::Unselected,
                ..Surroundings::SAFE
            },
            "mk7awaylabel",
            AWAY_PLACE,
            AWAY,
        ),
        (
            Surroundings {
                focus: Focus::Secure,
                ..Surroundings::SAFE
            },
            "mk7securelabel",
            SECURE_PLACE,
            SECURE,
        ),
    ] {
        test.surround(surroundings);
        unseen(&test, label, place, shows);
        test.mac.state().shows = KEPT;
        test.surround(Surroundings::SAFE);
    }
    test.click("resume");

    let now = test.main.executor().now();
    test.mac.state().focused = Focused::Moved {
        at: now,
        window: 1,
        is_arrival: false,
        title: Some("mk7window".into()),
        target: Target::Accessibility {
            role: "AXTextField".into(),
            label: Some(Label {
                text: "mk7fieldlabel".into(),
                source: Some(LabelSource::Description),
            }),
            bounds: None,
        },
        is_text_entry: true,
    };
    test.wait(1000);
    test.click("stop");
    assert_eq!(test.session().workflow.steps().len(), 5);
    test
}

fn review(folder: &Path, cx: &mut VisualTestContext) {
    cx.simulate_resize(size(px(1280.), px(6000.)));
    click("step-0", cx);
    write("field-title", "mk7title", cx);
    write("field-instruction", "mk7instruction", cx);
    write("field-rationale", "mk7rationale", cx);
    write("field-expected", "mk7expected", cx);
    write("field-observed", "mk7observed", cx);
    click("gate", cx);
    write("field-gate-name", "mk7gate", cx);
    write("field-gate-instruction", "mk7ask", cx);
    click("add-branch-note", cx);
    cx.simulate_input("mk7branch");
    write("field-branch-then-0", "mk7otherwise", cx);
    annotate("mk7annotation", cx);

    click("step-1", cx);
    write("field-title", "mk7excludedtext", cx);
    click("add-branch-note", cx);
    cx.simulate_input("mk7excludednote");
    write("field-branch-then-0", "mk7excludednote", cx);
    click("exclude", cx);

    // The image goes with what was drawn on it, and the text with it from everything written.
    click("step-3", cx);
    write("field-title", "mk7redactedlabel", cx);
    annotate("mk7redactedannotation", cx);
    click("annotate-before", cx);
    drag("annotation-0", (0.5, 0.5), (0.5, 0.5), cx);
    click("remove-annotation", cx);
    click("annotated", cx);
    click("redact-before", cx);
    drag("image-before", (0., 0.), (1., 1.), cx);
    click("apply-redaction", cx);
    cx.simulate_prompt_answer("Apply redaction");
    cx.run_until_parked();
    click("redact-text-label", cx);
    cx.simulate_input("Replaced");
    click("apply-text", cx);
    cx.simulate_prompt_answer("Replace text");
    cx.run_until_parked();

    click("step-4", cx);
    click("new-input", cx);
    cx.simulate_input("mk7parameter");
    write("field-input-description-0", "mk7description", cx);
    click("link-input-1", cx);
    click("toggle-details", cx);
    click("add-question", cx);
    cx.simulate_input("mk7question");
    click("toggle-details", cx);

    // The disk refuses an edit, and then a deletion.
    click("step-2", cx);
    wait_for_save(cx);
    set_mode(folder, 0o500);
    write("field-title", "mk7deletedtext", cx);
    wait_for_save(cx);
    assert!(is_shown("save-again", cx));
    set_mode(folder, 0o700);
    click("save-again", cx);
    let assets = folder.join("assets");
    set_mode(&assets, 0o500);
    click("delete-step", cx);
    cx.simulate_prompt_answer("Delete step");
    cx.run_until_parked();
    assert!(is_shown("save-again", cx));
    set_mode(&assets, 0o700);
    click("save-again", cx);
    assert!(!is_shown("save-again", cx) && !is_shown("step-4", cx));
    click("step-0", cx);
}

/// Adds a text label to the image from before.
fn annotate(text: &str, cx: &mut VisualTestContext) {
    click("annotate-before", cx);
    click("add-label", cx);
    cx.simulate_input(text);
    click("annotated", cx);
}

/// Looks at every part of the preview, and presses it, which does nothing. One is for each step,
/// one is before them and one after.
fn look_through_preview(steps: usize, cx: &mut VisualTestContext) {
    while is_shown("previous-part", cx) {
        click("previous-part", cx);
    }
    let mut parts = 1;
    click("guide", cx);
    while is_shown("next-part", cx) {
        click("next-part", cx);
        click("guide", cx);
        assert!(!is_shown("preview-image-problem", cx));
        parts += 1;
    }
    assert_eq!(parts, steps + 2);
}

/// Fails for each reason it can, and then exports in all formats.
fn export(folder: &Path, into: &Path, cx: &mut VisualTestContext) {
    let image = folder.join("assets/asset-001.png");
    let content = fs::read(&image).unwrap();
    fs::remove_file(&image).unwrap();
    export_to(&into.join("folder"), cx);
    assert!(is_shown("not-exported", cx) && is_shown("preview-problem", cx));
    fs::write(&image, content).unwrap();
    click("check-again", cx);

    let taken = into.join("mk7damaged");
    fs::write(&taken, "mine").unwrap();
    export_to(&taken, cx);
    assert!(is_shown("not-exported", cx));
    fs::remove_file(&taken).unwrap();
    set_mode(into, 0o500);
    export_to(&into.join("folder"), cx);
    assert!(is_shown("not-exported", cx));
    set_mode(into, 0o700);

    for (format, name) in [
        ("format-folder", "folder"),
        ("format-zip", "export.zip"),
        ("format-text", "export.md"),
    ] {
        click(format, cx);
        look_through_preview(INCLUDED, cx);
        export_to(&into.join(name), cx);
        assert!(is_shown("exported", cx), "{name}");
    }
}

/// Every file in a folder.
fn files(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found
}

/// Everything in the files of a recording, one after the other.
fn stored(folder: &Path) -> Vec<u8> {
    let files = files(folder).into_iter();
    files.flat_map(|path| fs::read(path).unwrap()).collect()
}

/// The markers that are in some bytes.
fn markers<'a>(all: &[&'a str], bytes: &[u8]) -> Vec<&'a str> {
    let is_in = |marker: &str| {
        let mut parts = bytes.windows(marker.len());
        parts.any(|part| part.eq_ignore_ascii_case(marker.as_bytes()))
    };
    all.iter().copied().filter(|marker| is_in(marker)).collect()
}

/// Whether a window that showed this can be seen in an image.
fn shows(image: &Path, red: u8) -> bool {
    let image = image::open(image).unwrap().into_rgba8();
    image.pixels().any(|pixel| pixel.0 == [red, 0, 0, 255])
}

/// An export has everything that was reviewed for it, and nothing else.
fn check_export(paths: &[PathBuf], has_images: bool) {
    let mut text = Vec::new();
    let mut images = Vec::new();
    for path in paths {
        let content = fs::read(path).unwrap();
        // Names count too, and the bytes of images as well as what they show.
        text.extend(path.file_name().unwrap().as_encoded_bytes());
        text.extend(content);
        if path.extension() == Some("png".as_ref()) {
            images.push(path);
        }
    }
    assert_eq!(markers(&PRIVATE, &text), [] as [&str; 0]);
    assert_eq!(markers(&EXPORTED, &text), EXPORTED);
    assert_eq!(!images.is_empty(), has_images);
    let is_seen = |red| images.iter().any(|image| shows(image, red));
    for red in [EXCLUDED, DELETED, REDACTED, PAUSED, AWAY, SECURE] {
        assert!(!is_seen(red), "{red}");
    }
    assert_eq!(is_seen(KEPT), has_images);
}

/// Recordings that cannot be opened, or not be saved.
fn fail(cx: &mut TestAppContext) {
    let mut other = cx.new_app();
    let mut test = Test::ready_for(
        "mk7unsaved",
        window(1, "com.example.mk7", "mk7app", "mk7window"),
        &mut other,
    );
    test.click("start");
    step(&test, "mk7keptlabel", KEPT_PLACE, KEPT);
    set_mode(&test.dir(), 0o500);
    test.press(control("mk7unsaved", KEPT_PLACE));
    test.click("pause");
    set_mode(&test.dir(), 0o700);
    let problem = test.session().summary.interruption;
    assert!(problem.is_some(), "it was stopped");

    for (file, content) in [
        ("workflow.json", r#"{"schemaVersion": "mk7damaged"}"#),
        (
            "journal.jsonl",
            "{\"mk7damaged\": 1}\n{\"mk7damaged\": 2}\n",
        ),
        (
            "session.json",
            r#"{"name": "mk7damaged", "state": "mk7damaged"}"#,
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = store.create("mk7damaged", "").unwrap();
        let path = root.path().join(id.to_string()).join(file);
        fs::write(path, content).unwrap();
        let mut other = cx.new_app();
        let (_, window) = start(root.path(), &mut other);
        if is_shown("open-0", window) {
            click("open-0", window);
        }
        assert!(store.open(id).is_err(), "{file}");
    }
}

struct StandardError;

impl log::Log for StandardError {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        eprintln!("{} {}: {}", record.level(), record.target(), record.args());
    }

    fn flush(&self) {}
}

#[gpui::test]
fn exports_have_what_was_reviewed_and_nothing_else(cx: &mut TestAppContext) {
    let is_logged = env::var_os(LOGGED).is_some();
    if is_logged {
        // More than the app ever writes, because it has no logger.
        log::set_logger(&StandardError).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
        log::error!("{LOG_CONTROL}");
        diagnostics::hide_panic_messages();
    }

    let mut test = record(cx);
    let folder = test.dir();
    // Everything was recorded that is not to be exported, except what happened during the breaks.
    let gone = ["mk7deletedlabel", DELETED_PLACE, "mk7redactedlabel"];
    let kept = ["mk7excludedlabel", EXCLUDED_PLACE, "mk7window"];
    let stored = stored(&folder);
    assert_eq!(markers(&gone, &stored), gone);
    assert_eq!(markers(&kept, &stored), kept);
    assert_eq!(markers(&BREAKS, &stored), [] as [&str; 0]);
    let assets = files(&folder.join("assets"));
    let is_stored = |red| assets.iter().any(|image| shows(image, red));
    assert!(
        [KEPT, EXCLUDED, DELETED, REDACTED]
            .into_iter()
            .all(is_stored)
    );
    assert!(![PAUSED, AWAY, SECURE].into_iter().any(is_stored));
    review(&folder, &mut test.main);
    assert_eq!(markers(&gone, &self::stored(&folder)), [] as [&str; 0]);
    review_for_export("mk7goal", 4, &mut test.main);
    wait_for_save(&mut test.main);
    let outside = tempfile::tempdir().unwrap();
    export(&folder, outside.path(), &mut test.main);

    check_export(&files(&outside.path().join("folder")), true);
    check_export(&[outside.path().join("export.md")], false);
    let zip = outside.path().join("export.zip");
    let packed = fs::read(&zip).unwrap();
    assert_eq!(markers(&PRIVATE, &packed), [] as [&str; 0]);
    let unpacked = tempfile::tempdir().unwrap();
    let mut unzip = Command::new("/usr/bin/unzip");
    unzip.arg("-q").arg(&zip).arg("-d").arg(unpacked.path());
    assert!(unzip.status().unwrap().success());
    check_export(&files(unpacked.path()), true);

    fail(cx);
    if is_logged {
        let failed = thread::spawn(|| panic!("mk7panic"));
        assert!(failed.join().is_err());
    }
}

/// Runs the journey again by itself, and searches everything that it wrote.
#[test]
fn nothing_captured_or_written_by_the_user_is_logged() {
    let journey = "workspace::journey_tests::exports_have_what_was_reviewed_and_nothing_else";
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", journey, "--nocapture"])
        .env(LOGGED, "1")
        .env("RUST_BACKTRACE", "1")
        .output()
        .unwrap();
    let logged = [output.stdout, output.stderr].concat();
    let shown = String::from_utf8_lossy(&logged);
    assert!(output.status.success(), "{shown}");
    assert!(shown.contains("1 passed"), "it did not run: {shown}");
    // The logger works, and the panic was reported.
    assert!(shown.contains(LOG_CONTROL) && shown.contains("had an internal error at"));
    let all = [&EXPORTED[..], &PRIVATE, &[REDACTED_PLACE]].concat();
    assert_eq!(markers(&all, &logged), [] as [&str; 0], "{shown}");
}

/// Remembers what was asked for, and finds nothing.
fn remember_requests(cx: &mut TestAppContext) -> Arc<Mutex<Vec<String>>> {
    let requests = Arc::<Mutex<Vec<String>>>::default();
    let remembered = requests.clone();
    let client = FakeHttpClient::create(move |request: Request<AsyncBody>| {
        remembered.lock().unwrap().push(request.uri().to_string());
        async { Ok(Response::builder().status(404).body(AsyncBody::default())?) }
    });
    cx.update(|cx| cx.set_http_client(client));
    requests
}

struct RemoteImage;

impl Render for RemoteImage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        img("https://mk7.example/control.png").size_full()
    }
}

#[gpui::test]
fn the_preview_loads_and_opens_nothing_that_a_text_refers_to(cx: &mut TestAppContext) {
    let remote = "![mk7](https://mk7.example/a.png) <img src=\"https://mk7.example/b.png\"> \
                  [mk7](https://mk7.example/c) https://mk7.example/d.png file:///etc/hosts";
    // The same on lines of their own, where Markdown and the preview have their images.
    let lines = "![](https://mk7.example/e.png)\n![](screenshots/../../mk7.png)\n\
                 <iframe src=\"https://mk7.example/f\"></iframe>";
    let requests = remember_requests(cx);
    let fixture = Fixture::new(|recording| {
        for (at_ms, label) in [(1000, remote), (2000, lines)] {
            let target = Target::Accessibility {
                role: "AXButton".into(),
                label: Some(Label {
                    text: label.into(),
                    source: Some(LabelSource::Title),
                }),
                bounds: None,
            };
            let none = Image::Unavailable(NoImage::NotInTime);
            record_click(recording, at_ms, target, none, none);
        }
    });
    let (_, window) = fixture.open(cx);
    window.simulate_resize(size(px(1280.), px(6000.)));
    write("field-title", remote, window);
    write("field-instruction", remote, window);
    write("field-expected", remote, window);
    click("add-branch-note", window);
    window.simulate_input(remote);
    write("field-branch-then-0", remote, window);
    click("toggle-details", window);
    write("field-trigger", remote, window);
    click("toggle-details", window);
    review_for_export(remote, 2, window);
    wait_for_save(window);
    for format in ["format-folder", "format-zip", "format-text"] {
        click(format, window);
        look_through_preview(2, window);
        assert!(!is_shown("preview-image", window) && !is_shown("preview-image-loading", window));
    }
    assert_eq!(window.opened_url(), None);
    assert_eq!(*requests.lock().unwrap(), [] as [String; 0]);

    // An image that does come from elsewhere would have been noticed.
    let (_, window) = cx.add_window_view(|_, _| RemoteImage);
    window.run_until_parked();
    assert_eq!(
        *requests.lock().unwrap(),
        ["https://mk7.example/control.png"]
    );
}
