use std::{collections::BTreeMap, os::unix::fs::PermissionsExt, thread, time::Duration};

use demonstral_engine::{Action, PauseReason, SuspendReason};
use demonstral_model::{ApprovalGate, AssetId, Decision, EventId};

use super::*;

pub fn ready_session(store: &SessionStore) -> SessionId {
    let id = store.create("Synthetic", "").unwrap();
    store.transition(id, SessionAction::MakeReady).unwrap();
    id
}

fn checkpoint(label: &str) -> Action {
    Action::Checkpoint {
        label: Some(label.into()),
    }
}

/// Every file in a directory, with its content.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(snapshot(&path));
        } else {
            files.insert(path.clone(), fs::read(&path).unwrap());
        }
    }
    files
}

fn names(store: &SessionStore) -> Vec<String> {
    let entries = store.list().unwrap();
    entries
        .into_iter()
        .map(|entry| entry.summary.unwrap().name)
        .collect()
}

#[test]
fn sessions_live_in_application_support() {
    assert_eq!(
        sessions_dir(Path::new("/Users/example")),
        Path::new("/Users/example/Library/Application Support/Demonstral/Sessions")
    );
}

#[test]
fn a_session_needs_a_name_but_no_goal() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path().join("Sessions"));
    assert!(store.list().unwrap().is_empty());
    assert!(matches!(
        store.create("  ", "goal"),
        Err(Error::NameRequired)
    ));
    assert!(!root.path().join("Sessions").exists());

    let without = store.create(" Book a slot ", " ").unwrap();
    let with = store.create("Other", "Find a free slot").unwrap();

    // A new store stands in for a restarted app.
    let store = SessionStore::new(root.path().join("Sessions"));
    let session = store.open(without).unwrap();
    assert_eq!(session.summary.name, "Book a slot");
    assert_eq!(session.summary.state, SessionState::Draft);
    assert_eq!(session.workflow.goal, None);
    assert!(session.workflow.steps().is_empty());
    assert_eq!(
        store.open(with).unwrap().workflow.goal.as_deref(),
        Some("Find a free slot")
    );
}

#[test]
fn everything_is_owner_only() {
    let root = tempfile::tempdir().unwrap();
    let app_dir = root.path().join("Demonstral");
    let store = SessionStore::new(app_dir.join("Sessions"));
    let id = ready_session(&store);
    let mut recording = store.start_recording(id).unwrap();
    recording.save_image(b"png").unwrap();
    recording.finish(9).unwrap();

    let mut pending = vec![app_dir];
    let mut checked = 0;
    while let Some(path) = pending.pop() {
        let metadata = fs::metadata(&path).unwrap();
        assert_eq!(metadata.permissions().mode() & 0o077, 0, "{path:?}");
        checked += 1;
        if metadata.is_dir() {
            pending.extend(fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        }
    }
    assert_eq!(checked, 8);
}

#[test]
fn the_most_recently_modified_session_comes_first() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let first = store.create("First", "").unwrap();
    thread::sleep(Duration::from_millis(5));
    store.create("Second", "").unwrap();
    fs::write(root.path().join(".DS_Store"), "").unwrap();
    assert_eq!(names(&store), ["Second", "First"]);

    thread::sleep(Duration::from_millis(5));
    store.save_workflow(first, &Workflow::default()).unwrap();
    assert_eq!(names(&store), ["First", "Second"]);

    let entry = &store.list().unwrap()[0];
    let on_disk: usize = snapshot(&store.dir(first)).values().map(Vec::len).sum();
    assert_eq!(entry.size, on_disk as u64);
}

#[test]
fn deleting_removes_the_folder_and_nothing_else() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let gone = store.create("Gone", "").unwrap();
    let kept = store.create("Kept", "").unwrap();
    let before = snapshot(&store.dir(kept));

    store.delete(gone).unwrap();
    assert!(!store.dir(gone).exists());
    assert_eq!(snapshot(&store.dir(kept)), before);
    assert_eq!(names(&store), ["Kept"]);
}

#[test]
fn events_and_steps_are_stored_separately() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = ready_session(&store);
    let mut recording = store.start_recording(id).unwrap();
    let image = recording.save_image(b"png").unwrap();
    let event = recording
        .append(1200, checkpoint("Price shown"), vec![image])
        .unwrap();
    recording.finish(9).unwrap();
    let journal = fs::read(store.dir(id).join(JOURNAL_FILE)).unwrap();

    let mut session = store.open(id).unwrap();
    session.workflow.add_step("Check the price", vec![event]);
    store.save_workflow(id, &session.workflow).unwrap();

    let reopened = store.open(id).unwrap();
    assert_eq!(reopened.workflow, session.workflow);
    assert_eq!(reopened.journal.events[0].at_ms, 1200);
    assert_eq!(reopened.journal.assets[0].path, "assets/asset-001.png");
    assert_eq!(reopened.summary.state, SessionState::Review);
    assert_eq!(fs::read(store.dir(id).join(JOURNAL_FILE)).unwrap(), journal);
}

#[test]
fn editing_an_exported_session_returns_it_to_review() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = ready_session(&store);
    store.start_recording(id).unwrap().finish(9).unwrap();
    store.transition(id, SessionAction::Export).unwrap();
    assert_eq!(
        store.open(id).unwrap().summary.state,
        SessionState::Completed
    );
    store.save_workflow(id, &Workflow::default()).unwrap();
    assert_eq!(store.open(id).unwrap().summary.state, SessionState::Review);
}

const ACTIONS: [SessionAction; 11] = [
    SessionAction::MakeReady,
    SessionAction::BackToDraft,
    SessionAction::Start,
    SessionAction::Pause,
    SessionAction::Suspend(SuspendReason::SecureField),
    SessionAction::Resume,
    SessionAction::Stop,
    SessionAction::FinishStopping,
    SessionAction::Interrupt(Interruption::UnexpectedExit),
    SessionAction::Export,
    SessionAction::Edit,
];

#[test]
fn rejected_transitions_leave_an_idle_session_untouched() {
    use SessionAction as A;
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());

    let draft = store.create("Draft", "").unwrap();
    let ready = ready_session(&store);
    let review = ready_session(&store);
    store.start_recording(review).unwrap().finish(9).unwrap();
    let completed = ready_session(&store);
    store.start_recording(completed).unwrap().finish(9).unwrap();
    store.transition(completed, A::Export).unwrap();
    let interrupted = ready_session(&store);
    drop(store.start_recording(interrupted).unwrap());
    store.open(interrupted).unwrap();

    for (id, state) in [
        (draft, SessionState::Draft),
        (ready, SessionState::Ready),
        (review, SessionState::Review),
        (completed, SessionState::Completed),
        (interrupted, SessionState::Interrupted),
    ] {
        assert_eq!(store.open(id).unwrap().summary.state, state);
        let before = snapshot(root.path());
        for action in ACTIONS {
            if state.after(action).is_err() {
                let result = store.transition(id, action);
                assert!(matches!(result, Err(Error::InvalidTransition(_))));
                assert_eq!(snapshot(root.path()), before, "{state:?} + {action:?}");
            }
        }
        if state != SessionState::Ready {
            assert!(store.start_recording(id).is_err());
            assert_eq!(snapshot(root.path()), before);
        }
    }
    // Starting is allowed from Ready, but only through `start_recording`.
    assert!(store.transition(ready, A::Start).is_err());
    assert_eq!(
        store.open(ready).unwrap().summary.state,
        SessionState::Ready
    );
}

#[test]
fn rejected_transitions_leave_an_active_session_untouched() {
    use SessionAction as A;
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let suspend = A::Suspend(SuspendReason::SecureField);
    for (path, state) in [
        (vec![], SessionState::Recording),
        (vec![A::Pause], SessionState::Paused(PauseReason::Manual)),
        (
            vec![suspend],
            SessionState::Paused(PauseReason::Suspended(SuspendReason::SecureField)),
        ),
        (vec![A::Stop], SessionState::Stopping),
    ] {
        let mut recording = store.start_recording(ready_session(&store)).unwrap();
        for action in path {
            recording.transition(action, 1).unwrap();
        }
        assert_eq!(recording.state(), state);
        let before = snapshot(root.path());
        for action in ACTIONS {
            if state.after(action).is_err() {
                let result = recording.transition(action, 1);
                assert!(matches!(result, Err(Error::InvalidTransition(_))));
                assert_eq!(recording.state(), state);
            }
        }
        if state != SessionState::Recording {
            assert!(recording.append(1, checkpoint("late"), vec![]).is_err());
            assert!(recording.save_image(b"late").is_err());
        }
        assert_eq!(snapshot(root.path()), before, "{state:?}");
    }
}

#[test]
fn a_live_recording_is_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = ready_session(&store);
    let mut recording = store.start_recording(id).unwrap();

    let listed = store.list().unwrap().remove(0).summary.unwrap();
    assert_eq!(listed.state, SessionState::Recording);
    assert!(matches!(store.open(id), Err(Error::InUse)));
    assert!(matches!(store.delete(id), Err(Error::InUse)));
    assert!(matches!(store.start_recording(id), Err(Error::InUse)));
    let edit = store.save_workflow(id, &Workflow::default());
    assert!(matches!(edit, Err(Error::InUse)));

    recording
        .append(1, checkpoint("still here"), vec![])
        .unwrap();
    recording.finish(9).unwrap();
    assert_eq!(store.open(id).unwrap().journal.events.len(), 1);
}

#[test]
fn changes_are_refused_while_someone_else_holds_the_session() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = ready_session(&store);
    // As a recording does just before it saves that it has started.
    let journal = File::open(store.dir(id).join(JOURNAL_FILE)).unwrap();
    journal::lock(&journal).unwrap();
    let before = snapshot(root.path());

    let transition = store.transition(id, SessionAction::BackToDraft);
    assert!(matches!(transition, Err(Error::InUse)));
    let edit = store.save_workflow(id, &Workflow::default());
    assert!(matches!(edit, Err(Error::InUse)));
    assert_eq!(snapshot(root.path()), before);

    drop(journal);
    store.transition(id, SessionAction::BackToDraft).unwrap();
}

#[test]
fn a_concurrent_edit_cannot_undo_the_start_of_a_recording() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    for _ in 0..10 {
        let id = ready_session(&store);
        let recording = thread::scope(|scope| {
            // Saves until the recording holds the session.
            let editor = scope.spawn(|| {
                while !matches!(
                    store.save_workflow(id, &Workflow::default()),
                    Err(Error::InUse)
                ) {}
            });
            let recording = loop {
                match store.start_recording(id) {
                    Err(Error::InUse) => thread::yield_now(),
                    result => break result.unwrap(),
                }
            };
            editor.join().unwrap();
            recording
        });
        let saved = SessionRecord::read(&store.dir(id)).unwrap();
        assert_eq!(saved.state, SessionState::Recording);
        recording.finish(9).unwrap();
    }
}

#[test]
fn recording_never_starts_on_top_of_earlier_events() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = ready_session(&store);
    fs::write(store.dir(id).join(JOURNAL_FILE), "{}\n").unwrap();
    let before = snapshot(root.path());
    assert!(matches!(store.start_recording(id), Err(Error::Damaged(_))));
    assert_eq!(snapshot(root.path()), before);
}

#[test]
fn an_abandoned_recording_is_interrupted_and_stays_so() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = ready_session(&store);
    drop(store.start_recording(id).unwrap());

    // Listing reports it without writing.
    let before = snapshot(root.path());
    let listed = store.list().unwrap().remove(0).summary.unwrap();
    assert_eq!(listed.state, SessionState::Interrupted);
    assert_eq!(snapshot(root.path()), before);

    store.open(id).unwrap();
    store.transition(id, SessionAction::Export).unwrap();
    let summary = store.open(id).unwrap().summary;
    assert_eq!(summary.state, SessionState::Completed);
    assert_eq!(summary.interruption, Some(Interruption::UnexpectedExit));
}

#[test]
fn unreadable_sessions_are_explained_and_left_unchanged() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let good = store.create("Good", "").unwrap();
    // Interrupted sessions, because those are the ones opening would normally update.
    let damage = |file: &str, from: &str, to: &str| {
        let id = ready_session(&store);
        let mut recording = store.start_recording(id).unwrap();
        recording.append(1, checkpoint("a"), vec![]).unwrap();
        recording.append(2, checkpoint("b"), vec![]).unwrap();
        drop(recording);
        let path = store.dir(id).join(file);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(from));
        fs::write(path, text.replacen(from, to, 1)).unwrap();
        id
    };
    let newer = r#""schemaVersion": 99"#;
    let session = r#""schemaVersion": 4"#;
    let workflow = r#""schemaVersion": 3"#;
    let cases = [
        (damage("session.json", "{", ""), "session.json", true),
        (
            damage("session.json", session, newer),
            "newer version",
            true,
        ),
        (damage("workflow.json", "[", "7"), "workflow.json", false),
        (
            damage("workflow.json", workflow, newer),
            "newer version",
            false,
        ),
        (
            damage(JOURNAL_FILE, "event-001", "event-1"),
            "line 2",
            false,
        ),
    ];
    let before = snapshot(root.path());

    for (id, explanation, known_from_list) in &cases {
        let error = store.open(*id).unwrap_err();
        assert!(error.to_string().contains(explanation), "{error}");
        let entries = store.list().unwrap();
        assert_eq!(entries.len(), cases.len() + 1);
        let entry = entries.iter().find(|entry| entry.id == *id).unwrap();
        assert_eq!(entry.summary.is_err(), *known_from_list, "{explanation}");
        assert!(entry.modified > SystemTime::UNIX_EPOCH);
        assert!(entry.size > 0);
    }
    assert_eq!(snapshot(root.path()), before);
    assert_eq!(store.open(good).unwrap().summary.name, "Good");

    // A damaged session can still be removed on request.
    store.delete(cases[0].0).unwrap();
    assert!(!store.dir(cases[0].0).exists());
}

#[test]
fn a_folder_without_its_files_is_reported() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = store.create("Emptied", "").unwrap();
    fs::remove_file(store.dir(id).join("session.json")).unwrap();
    let error = store.list().unwrap().remove(0).summary.unwrap_err();
    assert!(error.to_string().contains("session.json is missing"));
}

#[test]
fn missing_assets_are_reported() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = ready_session(&store);
    let mut recording = store.start_recording(id).unwrap();
    let lost = recording.save_image(b"one").unwrap();
    let kept = recording.save_image(b"two").unwrap();
    recording
        .append(1, checkpoint("a"), vec![lost, kept])
        .unwrap();
    recording
        .append(2, checkpoint("b"), vec![AssetId(9)])
        .unwrap();
    recording.finish(9).unwrap();
    fs::remove_file(store.dir(id).join("assets/asset-001.png")).unwrap();

    let session = store.open(id).unwrap();
    assert_eq!(
        session.missing_assets,
        [
            MissingAsset {
                id: lost,
                used_by: vec![EventId(1)]
            },
            MissingAsset {
                id: AssetId(9),
                used_by: vec![EventId(2)]
            },
        ]
    );
    assert_eq!(session.journal.events.len(), 2);
}

#[test]
fn every_recorded_event_becomes_one_step() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    for is_finished in [true, false] {
        let id = ready_session(&store);
        let mut recording = store.start_recording(id).unwrap();
        let first = recording.append(1, checkpoint("a"), vec![]).unwrap();
        let second = recording.append(2, checkpoint("b"), vec![]).unwrap();
        if is_finished {
            recording.finish(9).unwrap();
            let saved = document::read_workflow(&store.dir(id)).unwrap();
            assert_eq!(saved.workflow.steps().len(), 2);
        } else {
            drop(recording);
        }
        let workflow = store.open(id).unwrap().workflow;
        let steps: Vec<_> = workflow
            .steps()
            .iter()
            .map(|step| {
                (
                    step.id.0,
                    &*step.authored().instruction,
                    step.source_events.clone(),
                )
            })
            .collect();
        assert_eq!(steps, [(1, "a", vec![first]), (2, "b", vec![second])]);
        // Opening again, or after an edit, adds nothing.
        store.save_workflow(id, &workflow).unwrap();
        assert_eq!(store.open(id).unwrap().workflow, workflow);
    }
}

#[test]
fn authored_text_and_decisions_survive_a_restart_and_leave_the_events_alone() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = ready_session(&store);
    let mut recording = store.start_recording(id).unwrap();
    recording.append(1, checkpoint("a"), vec![]).unwrap();
    recording.append(2, checkpoint("b"), vec![]).unwrap();
    recording.finish(9).unwrap();
    let journal = fs::read(store.dir(id).join(JOURNAL_FILE)).unwrap();

    let mut workflow = store.open(id).unwrap().workflow;
    let [first, second] = [0, 1].map(|index| workflow.steps()[index].id);
    workflow.set_goal("Book a slot");
    workflow.edit_step(first, |step| {
        step.title = Some("Title".into());
        step.rationale = Some("Rationale".into());
        step.expected_outcome = Some("Expected".into());
        step.observed_outcome = Some("Observed".into());
        step.approval_gate = Some(ApprovalGate {
            name: "Price".into(),
            instruction: "Ask the account holder".into(),
        });
    });
    workflow.decide(first, Decision::Reviewed).unwrap();
    workflow.decide(second, Decision::Excluded).unwrap();
    store.save_workflow(id, &workflow).unwrap();

    let restarted = SessionStore::new(root.path());
    assert_eq!(restarted.open(id).unwrap().workflow, workflow);
    assert_eq!(fs::read(store.dir(id).join(JOURNAL_FILE)).unwrap(), journal);
}

#[test]
fn steps_saved_by_the_first_version_open_and_need_review() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = ready_session(&store);
    let mut recording = store.start_recording(id).unwrap();
    recording.append(1, checkpoint("a"), vec![]).unwrap();
    recording.finish(9).unwrap();
    fs::write(
        store.dir(id).join("workflow.json"),
        r#"{"schemaVersion": 1, "goal": "Goal", "steps": [
            {"id": "step-001", "instruction": "Mine", "sourceEvents": ["event-001"]}
        ], "lastStep": 1}"#,
    )
    .unwrap();
    let workflow = store.open(id).unwrap().workflow;
    assert_eq!(workflow.steps()[0].authored().instruction, "Mine");
    assert_eq!(workflow.undecided().count(), 1);
    store.save_workflow(id, &workflow).unwrap();
    assert_eq!(store.open(id).unwrap().workflow, workflow);
}

const SECRET: &str = "synthetic secret";

/// Three events, of which the second is about a secret. It shares one image with the first and
/// has one to itself.
fn session_with_secret(store: &SessionStore, is_finished: bool) -> SessionId {
    let id = ready_session(store);
    let mut recording = store.start_recording(id).unwrap();
    let shared = recording.save_image(b"shared").unwrap();
    recording.append(1, checkpoint("a"), vec![shared]).unwrap();
    let private = recording.save_image(SECRET.as_bytes()).unwrap();
    recording
        .append(2, checkpoint(SECRET), vec![shared, private])
        .unwrap();
    recording.append(3, checkpoint("c"), vec![]).unwrap();
    if is_finished {
        recording.finish(9).unwrap();
    }
    id
}

/// Deletes the step as the app does, stopping after `changes` changes to files.
fn delete_secret(store: &SessionStore, id: SessionId, changes: u32) -> Result<()> {
    let mut session = store.open(id).unwrap();
    let events = session.delete_step(StepId(2));
    assert_eq!(events, [EventId(2)]);
    files::crash::after(changes, || {
        store.delete_events(id, &session.workflow, &events)
    })
}

fn contains_secret(store: &SessionStore, id: SessionId) -> bool {
    let secret = SECRET.as_bytes();
    let files = snapshot(&store.dir(id));
    files
        .values()
        .any(|content| content.windows(secret.len()).any(|part| part == secret))
}

fn step_and_event_ids(session: &Session) -> (Vec<u32>, Vec<u64>) {
    let steps = session.workflow.steps().iter();
    let events = session.journal.events.iter();
    (
        steps.map(|step| step.id.0).collect(),
        events.map(|event| event.id.0).collect(),
    )
}

#[test]
fn a_deleted_step_leaves_nothing_behind_and_keeps_shared_images() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    for is_finished in [true, false] {
        let id = session_with_secret(&store, is_finished);
        assert!(contains_secret(&store, id));
        let journal = fs::read_to_string(store.dir(id).join(JOURNAL_FILE)).unwrap();
        delete_secret(&store, id, u32::MAX).unwrap();

        assert!(!contains_secret(&store, id));
        let files: Vec<_> = snapshot(&store.dir(id)).into_keys().collect();
        let expected = [
            "assets/asset-001.png",
            JOURNAL_FILE,
            "session.json",
            "workflow.json",
        ];
        assert_eq!(files, expected.map(|name| store.dir(id).join(name)));
        // Every other record is exactly as it was.
        let is_kept = |line: &&str| !line.contains(SECRET) && !line.contains("asset-002");
        let kept: String = journal.split_inclusive('\n').filter(is_kept).collect();
        let rewritten = fs::read_to_string(store.dir(id).join(JOURNAL_FILE)).unwrap();
        assert_eq!(rewritten, kept);

        let restarted = SessionStore::new(root.path());
        let mut session = restarted.open(id).unwrap();
        assert_eq!(step_and_event_ids(&session), (vec![1, 3], vec![1, 3]));
        assert!(session.missing_assets.is_empty());
        let shared = &session.journal.assets[0];
        assert_eq!(restarted.read_image(id, shared).unwrap(), b"shared");
        assert_eq!(session.workflow.add_step("New", vec![]), StepId(4));
    }
}

#[test]
fn deleting_the_last_steps_does_not_bring_any_back_or_reuse_an_id() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_secret(&store, false);
    for step in [3, 2, 1] {
        let mut session = store.open(id).unwrap();
        let events = session.delete_step(StepId(step));
        store.delete_events(id, &session.workflow, &events).unwrap();
    }
    let mut session = store.open(id).unwrap();
    assert_eq!(step_and_event_ids(&session), (vec![], vec![]));
    assert!(session.journal.assets.is_empty());
    assert_eq!(
        fs::read_dir(store.dir(id).join(ASSETS_DIR))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(session.workflow.add_step("New", vec![]), StepId(4));
}

#[test]
fn an_event_that_another_step_has_stays() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_secret(&store, true);
    let mut session = store.open(id).unwrap();
    let copy = session.workflow.add_step("Copy", vec![EventId(2)]);
    assert!(session.delete_step(StepId(2)).is_empty());
    assert_eq!(session.journal.events.len(), 3);
    assert_eq!(session.delete_step(copy), [EventId(2)]);
    assert_eq!(session.delete_step(copy), []);
}

#[test]
fn a_crash_while_deleting_leaves_all_of_the_old_or_all_of_the_new() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    // An interrupted session has its steps saved for the first time by the deletion.
    for is_finished in [true, false] {
        let (mut old, mut new, mut unfinished) = (0, 0, 0);
        for changes in 0.. {
            let id = session_with_secret(&store, is_finished);
            let is_done = delete_secret(&store, id, changes).is_ok();
            let was_clean = !contains_secret(&store, id);

            let store = SessionStore::new(root.path());
            let session = store.open(id).unwrap();
            assert!(session.missing_assets.is_empty(), "after {changes}");
            match step_and_event_ids(&session) {
                (steps, events) if steps == [1, 2, 3] && events == [1, 2, 3] => {
                    assert!(!is_done);
                    old += 1;
                    let private = &session.journal.assets[1];
                    let image = store.read_image(id, private).unwrap();
                    assert_eq!(image, SECRET.as_bytes());
                    // Trying again works, whatever was left behind.
                    delete_secret(&store, id, u32::MAX).unwrap();
                }
                (steps, events) if steps == [1, 3] && events == [1, 3] => {
                    new += 1;
                    unfinished += usize::from(!was_clean);
                }
                mixed => panic!("after {changes}: {mixed:?}"),
            }
            assert!(!contains_secret(&store, id), "after {changes}");
            assert!(!store.finish_deletion(id).unwrap(), "after {changes}");
            let count = snapshot(&store.dir(id)).len();
            assert_eq!(count, 4, "after {changes}");
            let again = store.open(id).unwrap();
            assert_eq!(step_and_event_ids(&again), (vec![1, 3], vec![1, 3]));
            if is_done {
                break;
            }
        }
        assert!(
            old > 0 && new > 1 && unfinished > 0,
            "{old} {new} {unfinished}"
        );
    }
}

#[test]
fn an_unfinished_deletion_shows_as_done_and_survives_other_changes() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_secret(&store, true);
    let assets = store.dir(id).join(ASSETS_DIR);
    let set_mode = |mode| fs::set_permissions(&assets, fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o500);
    assert!(delete_secret(&store, id, u32::MAX).is_err());

    // The image cannot be removed yet, but nothing refers to it any more.
    let mut session = store.open(id).unwrap();
    assert_eq!(step_and_event_ids(&session), (vec![1, 3], vec![1, 3]));
    assert_eq!(session.journal.assets.len(), 1);
    session.workflow.set_goal("Book a slot");
    store.save_workflow(id, &session.workflow).unwrap();
    assert!(contains_secret(&store, id));

    set_mode(0o700);
    assert!(store.finish_deletion(id).unwrap());
    assert!(!contains_secret(&store, id));
    let session = store.open(id).unwrap();
    assert_eq!(session.workflow.goal.as_deref(), Some("Book a slot"));
}

#[test]
fn a_damaged_journal_is_not_rewritten() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_secret(&store, true);
    let mut session = store.open(id).unwrap();
    let events = session.delete_step(StepId(2));
    let path = store.dir(id).join(JOURNAL_FILE);
    let journal = fs::read_to_string(&path).unwrap();
    fs::write(&path, journal.replace("event-003", "event-3")).unwrap();
    let before = snapshot(root.path());
    let deleted = store.delete_events(id, &session.workflow, &events);
    assert!(matches!(deleted, Err(Error::Damaged(_))));
    assert_eq!(snapshot(root.path()), before);
}

#[test]
fn a_record_that_was_cut_short_is_still_reported_after_a_deletion() {
    use std::io::Write;
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_secret(&store, false);
    let path = store.dir(id).join(JOURNAL_FILE);
    let mut journal = OpenOptions::new().append(true).open(path).unwrap();
    journal.write_all(br#"{"record":"event","id"#).unwrap();
    drop(journal);
    delete_secret(&store, id, u32::MAX).unwrap();
    let session = store.open(id).unwrap();
    assert!(session.journal.ignored_last_record);
    assert_eq!(step_and_event_ids(&session), (vec![1, 3], vec![1, 3]));
}

#[test]
fn the_session_stays_locked_while_its_journal_is_replaced() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_secret(&store, true);
    let dir = store.dir(id);
    let read = || journal::open_locked(&dir, OpenOptions::new().read(true));
    let old = read().unwrap();
    let new = journal::remove_records(&dir, &[EventId(2)], &[]).unwrap();
    // The old file no longer counts, and the new one was never free.
    drop(old);
    assert!(matches!(read(), Err(Error::InUse)));
    drop(new);
    read().unwrap();
}
