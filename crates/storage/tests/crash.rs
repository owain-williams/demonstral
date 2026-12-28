//! Kills a real process while it records synthetic events, then reopens its session.

use std::{
    fs::OpenOptions,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
};

use demonstral_engine::{
    Action, Checkpoint, HumanLabel, Image, Interruption, NoImage, SessionAction, SessionState,
    WindowContext,
};
use demonstral_storage::SessionStore;

const ROOT: &str = "DEMONSTRAL_CRASH_TEST_ROOT";
const SAVED: &str = "saved ";

/// Not a test of its own: the parent runs it in a second process and kills it.
#[test]
#[ignore = "started by the test below"]
fn record_until_killed() {
    let Some(root) = std::env::var_os(ROOT) else {
        return;
    };
    let store = SessionStore::new(PathBuf::from(root));
    let id = store.create("Killed", "").unwrap();
    store.transition(id, SessionAction::MakeReady).unwrap();
    let mut recording = store.start_recording(id).unwrap();
    let mut stdout = std::io::stdout();
    for at_ms in 0..=u64::MAX {
        let action = Action::Checkpoint(Box::new(Checkpoint {
            label: HumanLabel::new(&format!("moment {at_ms}")),
            window: WindowContext {
                app: "Synthetic".into(),
                title: None,
            },
            image: Image::Unavailable(NoImage::NotInTime),
        }));
        let event = recording.append(at_ms, action, vec![]).unwrap();
        writeln!(stdout, "\n{SAVED}{event}").unwrap();
        stdout.flush().unwrap();
    }
}

#[test]
fn every_saved_event_survives_a_killed_process() {
    let root = tempfile::tempdir().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "record_until_killed", "--ignored", "--nocapture"])
        .env(ROOT, root.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut text = String::new();
    while text.matches(SAVED).count() < 25 {
        assert_ne!(
            output.read_line(&mut text).unwrap(),
            0,
            "ended early: {text}"
        );
    }
    child.kill().unwrap();
    child.wait().unwrap();
    // Whatever it reported between the last line read and being killed counts too.
    output.read_to_string(&mut text).unwrap();
    let reported: Vec<_> = text
        .split_inclusive('\n')
        .filter_map(|line| line.strip_suffix('\n')?.strip_prefix(SAVED))
        .collect();

    let store = SessionStore::new(root.path());
    let entry = store.list().unwrap().remove(0);
    let journal = root.path().join(entry.id.to_string()).join("journal.jsonl");
    // Being killed rarely cuts a record short, so do that by hand.
    OpenOptions::new()
        .append(true)
        .open(journal)
        .unwrap()
        .write_all(br#"{"record":"event","id":"event-9"#)
        .unwrap();

    let session = store.open(entry.id).unwrap();
    let ids: Vec<_> = session
        .journal
        .events
        .iter()
        .map(|event| event.id.to_string())
        .collect();
    assert!(reported.len() >= 25);
    assert_eq!(ids[..reported.len()], reported);
    // At most one more was saved without there being time to report it.
    assert!(ids.len() <= reported.len() + 1);
    assert!(session.journal.ignored_last_record);
    assert_eq!(session.summary.state, SessionState::Interrupted);
    assert_eq!(
        session.summary.interruption,
        Some(Interruption::UnexpectedExit)
    );

    // Reopening does not start recording again, and nothing else can either.
    assert!(store.start_recording(entry.id).is_err());
    let again = store.open(entry.id).unwrap();
    assert_eq!(again.summary, session.summary);
    assert_eq!(again.journal.events, session.journal.events);
}
