use std::{collections::BTreeMap, os::unix::fs::PermissionsExt, thread, time::Duration};

use demonstral_engine::{
    Action, Checkpoint, Event, Frame, Image, Interaction, Label, LabelSource, Mapping, NoImage,
    PauseReason, Scope, ScreenPoint, Shot, SuspendReason, Target, WindowContext,
};
use demonstral_model::{ApprovalGate, Area, AssetId, BranchNote, Decision, EventId, Mark, Spot};

use super::*;

pub fn ready_session(store: &SessionStore) -> SessionId {
    let id = store.create("Synthetic", "").unwrap();
    store.transition(id, SessionAction::MakeReady).unwrap();
    id
}

fn checkpoint(label: &str) -> Action {
    Action::Checkpoint(Box::new(Checkpoint {
        label: Some(label.into()),
        ..Checkpoint::default()
    }))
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
    let journal = journal::lock(journal).unwrap();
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
fn a_process_that_is_being_started_does_not_prolong_a_lock() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = ready_session(&store);
    let journal = File::open(store.dir(id).join(JOURNAL_FILE)).unwrap();
    // Shares the lock, as the copy in a new process does.
    let _copy = journal.try_clone().unwrap();
    drop(journal::lock(journal).unwrap());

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
    let session = r#""schemaVersion": 7"#;
    let workflow = r#""schemaVersion": 9"#;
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
    workflow.edit_details(|details| {
        details.trigger = Some("A customer calls".into());
        details.questions = vec!["Who pays?".into(), "By when?".into()];
    });
    workflow.edit_step(first, |step| {
        step.title = Some("Title".into());
        step.rationale = Some("Rationale".into());
        step.expected_outcome = Some("Expected".into());
        step.observed_outcome = Some("Observed".into());
        step.approval_gate = Some(ApprovalGate {
            name: "Price".into(),
            instruction: "Ask the account holder".into(),
        });
        step.branch_notes.push(BranchNote {
            condition: "No slot is free".into(),
            outcome: "Choose another date".into(),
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
    let removal = session.delete_step(StepId(2));
    assert_eq!(removal.deleted_events, [EventId(2)]);
    files::crash::after(changes, || store.remove(id, &session.workflow, removal))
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
        let removal = session.delete_step(StepId(step));
        store.remove(id, &session.workflow, removal).unwrap();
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
    assert_eq!(session.delete_step(copy).deleted_events, [EventId(2)]);
    assert!(session.delete_step(copy).is_empty());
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
            assert!(!store.finish_removal(id).unwrap(), "after {changes}");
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
    assert!(store.finish_removal(id).unwrap());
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
    let removal = session.delete_step(StepId(2));
    let path = store.dir(id).join(JOURNAL_FILE);
    let journal = fs::read_to_string(&path).unwrap();
    fs::write(&path, journal.replace("event-003", "event-3")).unwrap();
    let before = snapshot(root.path());
    let deleted = store.remove(id, &session.workflow, removal);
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
    let removal = Removal {
        deleted_events: vec![EventId(2)],
        ..Removal::default()
    };
    let new = journal::rewrite(&dir, &removal, &[]).unwrap();
    // The old file no longer counts, and the new one was never free.
    drop(old);
    assert!(matches!(read(), Err(Error::InUse)));
    drop(new);
    read().unwrap();
}

const BLACK: [u8; 4] = [0, 0, 0, 255];
/// The colour of the secret part of an image.
const PRIVATE: [u8; 4] = [201, 73, 18, 255];

/// An image of 4 by 2 pixels, of which the 2 in the middle of the first row are secret.
fn private_shot(shows: u8) -> Shot {
    let origin = ScreenPoint { x: 0., y: 0. };
    let [o, p] = [[shows, 1, 1, 255], PRIVATE];
    Shot {
        scope: Scope::Window(1),
        width: 4,
        height: 2,
        mapping: Mapping { origin, scale: 1. },
        window: origin,
        pixels: [o, p, p, o, o, o, o, o].concat(),
    }
}

fn click(label: &str, title: &str, before: Image, after: Image) -> Action {
    Action::Click(Box::new(Interaction {
        window: WindowContext {
            app: Some("Fixture".into()),
            title: Some(title.into()),
            number: 1,
        },
        target: Target::Accessibility {
            role: "AXButton".into(),
            label: Some(Label {
                text: label.into(),
                source: Some(LabelSource::Title),
            }),
            bounds: None,
        },
        before,
        after,
    }))
}

/// Three clicks. The first two share an image with a secret, and the secret is also the label of
/// the second and part of the title of the third. Every step is reviewed.
fn session_with_private_image(store: &SessionStore, is_finished: bool) -> SessionId {
    let id = store
        .create(&format!("About the {SECRET}"), "Synthetic")
        .unwrap();
    store.transition(id, SessionAction::MakeReady).unwrap();
    let mut recording = store.start_recording(id).unwrap();
    let mut save = |shows| {
        let frame = Frame {
            shot: private_shot(shows),
            taken_from_ms: 0,
            taken_until_ms: 1,
        };
        let asset = recording.save_shot(&frame.shot).unwrap();
        Image::Captured(frame.screenshot(asset))
    };
    let (shared, other) = (save(1), save(2));
    let none = Image::Unavailable(NoImage::NotInTime);
    for (at_ms, label, title, before, after) in [
        (1, "Next", "Window", none, shared),
        (2, SECRET, "Window", shared, none),
        (3, "Next", "The synthetic secret of today", other, none),
    ] {
        let evidence = [before, after];
        let evidence = evidence.iter().filter_map(Image::screenshot);
        let evidence = evidence.map(|screenshot| screenshot.asset).collect();
        recording
            .append(at_ms, click(label, title, before, after), evidence)
            .unwrap();
    }
    if is_finished {
        recording.finish(9).unwrap();
    } else {
        drop(recording);
    }
    let mut workflow = store.open(id).unwrap().workflow;
    let steps: Vec<_> = workflow.steps().iter().map(|step| step.id).collect();
    for step in steps {
        workflow.decide(step, Decision::Reviewed).unwrap();
    }
    store.save_workflow(id, &workflow).unwrap();
    id
}

fn private_area() -> Vec<MaskedArea> {
    vec![MaskedArea {
        x: 1,
        y: 0,
        width: 2,
        height: 1,
    }]
}

/// `None` for a file that was cut short.
fn pixels(file: &[u8]) -> Option<Vec<u8>> {
    let mut reader = png::Decoder::new(io::Cursor::new(file)).read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    reader.next_frame(&mut pixels).ok()?;
    Some(pixels)
}

/// How many files show the secret colour. Also counts temporary files.
fn private_images(store: &SessionStore, id: SessionId) -> usize {
    let files = snapshot(&store.dir(id).join(ASSETS_DIR)).into_values();
    let shows = |file: &Vec<u8>| {
        pixels(file).is_some_and(|pixels| pixels.chunks(4).any(|pixel| pixel == PRIVATE))
    };
    files.filter(shows).count()
}

fn undecided(session: &Session) -> Vec<u32> {
    let undecided = session.workflow.undecided();
    undecided.map(|step| step.id.0).collect()
}

/// The images each event uses, in order.
fn images(session: &Session) -> Vec<Vec<u64>> {
    let events = session.journal.events.iter();
    events
        .map(|event| event.assets().map(|asset| asset.0).collect())
        .collect()
}

#[test]
fn a_redacted_image_replaces_the_original_everywhere() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    for is_finished in [true, false] {
        let id = session_with_private_image(&store, is_finished);
        // A crash while recording can leave an image that nothing lists.
        let assets = store.dir(id).join(ASSETS_DIR);
        fs::copy(assets.join("asset-001.png"), assets.join("asset-009.png")).unwrap();
        let mut session = store.open(id).unwrap();
        let (new, removal) = session.redact_image(AssetId(1), private_area()).unwrap();
        assert_eq!(new, AssetId(3));
        store.remove(id, &session.workflow, removal).unwrap();

        let reopened = store.open(id).unwrap();
        assert_eq!(reopened.journal.events, session.journal.events);
        assert_eq!(reopened.journal.assets, session.journal.assets);
        assert_eq!(images(&reopened), [[3, 3], [3, 3], [2, 2]]);
        assert_eq!(undecided(&reopened), [1, 2]);
        let mut names: Vec<_> = snapshot(&assets).into_keys().collect();
        names.sort();
        assert_eq!(
            names,
            ["asset-002.png", "asset-003.png"].map(|name| assets.join(name))
        );
        let listed = &reopened.journal.assets;
        let redacted: Vec<_> = listed.iter().map(|asset| asset.redacted).collect();
        assert_eq!(redacted, [false, true]);
        let shown = pixels(&store.read_image(id, &listed[1]).unwrap()).unwrap();
        let o = [1, 1, 1, 255];
        assert_eq!(shown, [o, BLACK, BLACK, o, o, o, o, o].concat());
        // The other image was not redacted.
        assert_eq!(private_images(&store, id), 1);
    }
}

#[test]
fn a_redacted_text_is_gone_from_every_file() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    for replacement in ["Submit", " "] {
        let id = session_with_private_image(&store, true);
        let mut session = store.open(id).unwrap();
        session.workflow.set_goal("Use the synthetic secret");
        session.workflow.edit_details(|details| {
            details.questions = vec!["Is synthetic secret still valid?".into()];
        });
        let label = CapturedText::Label;
        let contained = session.redact_text(EventId(2), label, "My synthetic secret");
        assert_eq!(
            contained.err(),
            Some(RedactionRefused::ReplacementContainsOriginal)
        );
        assert!(undecided(&session).is_empty());
        let removal = session.redact_text(EventId(2), label, replacement).unwrap();
        store.remove(id, &session.workflow, removal).unwrap();
        assert!(!contains_secret(&store, id));

        let reopened = store.open(id).unwrap();
        assert_eq!(reopened.journal.events, session.journal.events);
        assert_eq!(reopened.summary.name, session.summary.name);
        let shown = match replacement {
            " " => "[removed]",
            text => text,
        };
        assert_eq!(reopened.summary.name, format!("About the {shown}"));
        assert_eq!(reopened.workflow.goal, Some(format!("Use the {shown}")));
        let [first, second, third] = &reopened.journal.events[..] else {
            panic!("events are missing");
        };
        assert!(first.redacted.is_empty());
        assert_eq!(second.redacted, [label]);
        let left = (replacement != " ").then_some("Submit");
        assert_eq!(second.text(label), left);
        assert_eq!(third.redacted, [CapturedText::WindowTitle]);
        let title = format!("The {shown} of today");
        assert_eq!(third.text(CapturedText::WindowTitle), Some(&*title));
        let instruction = &reopened.workflow.steps()[1].authored().instruction;
        assert_eq!(*instruction, format!("Click “{shown}” (button)"));
        assert_eq!(undecided(&reopened), [2, 3]);
        // The images are as they were.
        assert_eq!(images(&reopened), [[1, 1], [1, 1], [2, 2]]);
    }
}

/// Redacts the shared image, then the secret, and then the redacted image once more, all in one
/// go.
fn redact_all(store: &SessionStore, id: SessionId, changes: u32) -> Result<()> {
    let mut session = store.open(id).unwrap();
    let shared = session.journal.events[1].assets().next().unwrap();
    let (new, mut removal) = session.redact_image(shared, private_area()).unwrap();
    // Not there any more if this is not the first attempt.
    if let Ok(text) = session.redact_text(EventId(2), CapturedText::Label, "") {
        removal.then(text);
    }
    removal.then(session.redact_image(new, private_area()).unwrap().1);
    files::crash::after(changes, || store.remove(id, &session.workflow, removal))
}

/// Stops redacting after every possible number of changes. Nothing may ever show a masked image
/// and still keep the original.
fn crash_while_redacting(is_finished: bool) {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let (mut old, mut new, mut unfinished) = (0, 0, 0);
    for changes in 0.. {
        let id = session_with_private_image(&store, is_finished);
        let is_done = redact_all(&store, id, changes).is_ok();
        let was_clean = private_images(&store, id) == 1;

        let store = SessionStore::new(root.path());
        let session = store.open(id).unwrap();
        assert!(session.missing_assets.is_empty(), "after {changes}");
        assert!(session.unfinished_removal.is_none(), "after {changes}");
        let shared = images(&session)[1][0];
        if shared == 1 {
            // Nothing has happened yet, and the user sees that.
            assert!(!is_done);
            old += 1;
            assert!(undecided(&session).is_empty(), "after {changes}");
            let label = session.journal.events[1].text(CapturedText::Label);
            assert_eq!(label, Some(SECRET));
            redact_all(&store, id, u32::MAX).unwrap();
        } else {
            new += 1;
            unfinished += usize::from(!was_clean);
            assert_eq!(undecided(&session), [1, 2, 3], "after {changes}");
        }
        // Only the image that was never redacted is left, and no stray file.
        assert_eq!(private_images(&store, id), 1, "after {changes}");
        assert_eq!(snapshot(&store.dir(id)).len(), 5, "after {changes}");
        assert!(!contains_secret(&store, id), "after {changes}");
        assert!(!store.finish_removal(id).unwrap(), "after {changes}");
        if is_done {
            break;
        }
    }
    assert!(
        old > 0 && new > 1 && unfinished > 0,
        "{old} {new} {unfinished}"
    );
}

// Two tests, so that they run at the same time.
#[test]
fn a_crash_while_redacting_never_keeps_the_original_silently() {
    crash_while_redacting(true);
}

#[test]
fn a_crash_while_redacting_an_interrupted_recording_does_not_either() {
    crash_while_redacting(false);
}

#[test]
fn an_original_that_cannot_be_removed_yet_is_reported_until_it_is() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_private_image(&store, true);
    let mut session = store.open(id).unwrap();
    let (_, removal) = session.redact_image(AssetId(1), private_area()).unwrap();
    // Far enough for the change to count, but not for the original to be removed.
    let removed = (0..).find(|changes| {
        let removal = removal.clone();
        let removed =
            files::crash::after(*changes, || store.remove(id, &session.workflow, removal));
        assert!(removed.is_err());
        !document::read_workflow(&store.dir(id))
            .unwrap()
            .removal
            .is_empty()
    });
    assert!(removed.is_some());
    assert_eq!(private_images(&store, id), 2);
    let assets = store.dir(id).join(ASSETS_DIR);
    let set_mode = |mode| fs::set_permissions(&assets, fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o500);
    let mut session = store.open(id).unwrap();
    assert_eq!(images(&session)[1], [3, 3]);
    assert!(session.unfinished_removal.is_some());

    // Redacting something else meanwhile neither loses it nor uses an ID twice.
    set_mode(0o700);
    let (new, removal) = session.redact_image(AssetId(2), private_area()).unwrap();
    assert_eq!(new, AssetId(4));
    store.remove(id, &session.workflow, removal).unwrap();
    assert_eq!(private_images(&store, id), 0);
    let session = store.open(id).unwrap();
    assert!(session.unfinished_removal.is_none());
    assert_eq!(images(&session), [[3, 3], [3, 3], [4, 4]]);
}

#[test]
fn a_record_that_was_cut_short_does_not_swallow_a_redacted_image() {
    use std::io::Write;
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_private_image(&store, false);
    let path = store.dir(id).join(JOURNAL_FILE);
    let mut journal = OpenOptions::new().append(true).open(path).unwrap();
    journal.write_all(br#"{"record":"event","id"#).unwrap();
    drop(journal);
    let mut session = store.open(id).unwrap();
    let (new, removal) = session.redact_image(AssetId(1), private_area()).unwrap();
    store.remove(id, &session.workflow, removal).unwrap();
    let session = store.open(id).unwrap();
    assert!(session.journal.ignored_last_record);
    assert_eq!(session.journal.assets.last().unwrap().id, new);
}

#[test]
fn an_image_that_cannot_be_read_is_not_redacted() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_private_image(&store, true);
    let mut session = store.open(id).unwrap();
    assert!(session.redact_image(AssetId(7), private_area()).is_none());
    assert!(session.redact_image(AssetId(1), Vec::new()).is_none());
    fs::write(store.dir(id).join("assets/asset-001.png"), "damaged").unwrap();
    let before = snapshot(root.path());
    let (_, removal) = session.redact_image(AssetId(1), private_area()).unwrap();
    let removed = store.remove(id, &session.workflow, removal);
    assert!(matches!(removed, Err(Error::Damaged(_))));
    assert_eq!(snapshot(root.path()), before);
}

#[test]
fn a_record_that_was_cut_short_does_not_keep_what_was_removed() {
    use std::io::Write;
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let redact_text: fn(&mut Session) -> Removal = |session| {
        let label = CapturedText::Label;
        session.redact_text(EventId(2), label, "").unwrap()
    };
    let redact_image: fn(&mut Session) -> Removal =
        |session| session.redact_image(AssetId(1), private_area()).unwrap().1;
    let whole = serde_json::to_string(&journal::Record::Event(Event {
        id: EventId(4),
        at_ms: 4,
        action: click(
            SECRET,
            SECRET,
            Image::Unavailable(NoImage::NotInTime),
            Image::Unavailable(NoImage::NotInTime),
        ),
        evidence: Vec::new(),
        redacted: Vec::new(),
    }))
    .unwrap();
    let after_secret = whole.rfind(SECRET).unwrap() + SECRET.len();
    // Cut short after the secret, or only without its newline.
    for tail in [&whole[..after_secret], &whole] {
        for (remove, is_text) in [(redact_text, true), (redact_image, false)] {
            let id = session_with_private_image(&store, false);
            let path = store.dir(id).join(JOURNAL_FILE);
            let mut journal = OpenOptions::new().append(true).open(&path).unwrap();
            journal.write_all(tail.as_bytes()).unwrap();
            drop(journal);

            let mut session = store.open(id).unwrap();
            assert_eq!(session.journal.events.len(), 3);
            let removal = remove(&mut session);
            store.remove(id, &session.workflow, removal).unwrap();
            let left = fs::read_to_string(&path).unwrap();
            assert!(left.ends_with("\n{"));
            // Redacting the label removes the secret everywhere.
            if is_text {
                assert!(!contains_secret(&store, id));
            }

            // It is still reported, and another removal changes nothing about that.
            let mut session = store.open(id).unwrap();
            assert!(session.journal.ignored_last_record);
            assert_eq!(session.journal.events.len(), 3);
            let removal = session.delete_step(StepId(1));
            store.remove(id, &session.workflow, removal).unwrap();
            let session = store.open(id).unwrap();
            assert!(session.journal.ignored_last_record);
            assert_eq!(session.journal.events.len(), 2);
        }
    }
}

#[test]
fn only_what_was_exported_is_marked_as_completed() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_private_image(&store, true);
    let state = || store.open(id).unwrap().summary.state;
    let exported = store.open(id).unwrap().workflow;
    let mut later = exported.clone();
    later.set_goal("Another goal");
    store.save_workflow(id, &later).unwrap();
    let refused = store.mark_exported(id, &exported);
    assert!(matches!(refused, Err(Error::ChangedSinceExport)));
    assert_eq!(state(), SessionState::Review);
    // The second time it is completed already.
    for _ in 0..2 {
        store.mark_exported(id, &later).unwrap();
        assert_eq!(state(), SessionState::Completed);
    }
    store.save_workflow(id, &later).unwrap();
    assert_eq!(state(), SessionState::Review);
}

#[test]
fn a_read_image_has_the_pixels_and_nothing_else() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = ready_session(&store);
    let pixels = [9, 8, 7, 255].repeat(6);
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, 3, 2);
    encoder.set_color(png::ColorType::Rgba);
    encoder
        .add_text_chunk("Comment".into(), SECRET.into())
        .unwrap();
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    file.extend(SECRET.as_bytes());
    let mut recording = store.start_recording(id).unwrap();
    recording.save_image(&file).unwrap();
    recording.finish(9).unwrap();

    let session = store.open(id).unwrap();
    let clean = store.read_pixels(id, &session.journal.assets[0]).unwrap();
    assert_eq!((clean.width, clean.height), (3, 2));
    assert_eq!(
        clean.encode().unwrap(),
        picture::encode(3, 2, &pixels).unwrap()
    );
}

fn label(text: &str) -> Mark {
    Mark::Label {
        at: Spot { x: 1, y: 1 },
        text: text.into(),
    }
}

fn annotate(session: &mut Session, image: u64, mark: Mark) {
    let step = Some(session.workflow.steps()[0].id);
    let add = |all: &mut Annotations| all.marks.push(mark);
    assert!(session.annotate(AssetId(image), Kind::Annotation, step, add));
}

fn has_text(store: &SessionStore, id: SessionId, text: &str) -> bool {
    let files = snapshot(&store.dir(id));
    let is_in = |file: &Vec<u8>| file.windows(text.len()).any(|part| part == text.as_bytes());
    files.values().any(is_in)
}

#[test]
fn annotations_survive_a_restart_and_leave_the_image_alone() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_private_image(&store, true);
    let assets = store.dir(id).join(ASSETS_DIR);
    let before = snapshot(&assets);
    let journal = fs::read(store.dir(id).join(JOURNAL_FILE)).unwrap();
    let mut session = store.open(id).unwrap();
    let area = Area {
        x: 1,
        y: 0,
        width: 2,
        height: 1,
    };
    annotate(&mut session, 1, Mark::Highlight(area));
    let [from, to] = [Spot { x: 0, y: 1 }, Spot { x: 3, y: 0 }];
    annotate(&mut session, 1, Mark::Arrow { from, to });
    annotate(&mut session, 1, label("Look here"));
    let crop = |all: &mut Annotations| all.crop = Some(area);
    assert!(session.annotate(AssetId(1), Kind::Annotation, None, crop));
    // The first two steps share the image.
    assert_eq!(undecided(&session), [1, 2]);
    // Nothing would ever show or remove this one.
    assert!(!session.annotate(AssetId(7), Kind::Annotation, None, crop));
    store.save_workflow(id, &session.workflow).unwrap();

    let reopened = store.open(id).unwrap();
    assert_eq!(reopened.workflow, session.workflow);
    let annotations = reopened.workflow.annotations(AssetId(1)).unwrap();
    assert_eq!((annotations.marks.len(), annotations.crop), (3, Some(area)));
    assert_eq!(snapshot(&assets), before);
    let after = fs::read(store.dir(id).join(JOURNAL_FILE)).unwrap();
    assert_eq!(after, journal);
}

#[test]
fn annotations_stay_on_a_redacted_image_and_go_with_a_deleted_one() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_private_image(&store, true);
    let mut session = store.open(id).unwrap();
    annotate(&mut session, 1, label("On the shared image"));
    annotate(&mut session, 2, label("On the other image"));
    let drawn = session.workflow.annotations(AssetId(1)).cloned();
    let (new, removal) = session.redact_image(AssetId(1), private_area()).unwrap();
    store.remove(id, &session.workflow, removal).unwrap();
    let mut session = store.open(id).unwrap();
    assert_eq!(session.workflow.annotations(new).cloned(), drawn);
    assert_eq!(session.workflow.annotations(AssetId(1)), None);

    // Used by the last step only.
    let removal = session.delete_step(StepId(3));
    assert_eq!(session.workflow.annotated_images().count(), 1);
    store.remove(id, &session.workflow, removal).unwrap();
    assert!(!has_text(&store, id, "On the other image"));
    let removal = session.delete_step(StepId(2));
    assert_eq!(session.workflow.annotated_images().count(), 1);
    store.remove(id, &session.workflow, removal).unwrap();
    assert!(has_text(&store, id, "On the shared image"));
    let removal = session.delete_step(StepId(1));
    store.remove(id, &session.workflow, removal).unwrap();
    assert!(!has_text(&store, id, "On the shared image"));
}

#[test]
fn a_redacted_text_goes_from_annotations_too_and_reopens_their_steps() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path());
    let id = session_with_private_image(&store, true);
    let mut session = store.open(id).unwrap();
    annotate(&mut session, 2, label(&format!("Not the {SECRET}")));
    for step in [1, 2, 3].map(StepId) {
        session.workflow.decide(step, Decision::Reviewed).unwrap();
    }
    let removal = session
        .redact_text(EventId(2), CapturedText::Label, "code")
        .unwrap();
    store.remove(id, &session.workflow, removal).unwrap();
    assert!(!has_text(&store, id, SECRET));
    let texts = session.workflow.annotations(AssetId(2)).unwrap();
    assert_eq!(texts.texts().collect::<Vec<_>>(), ["Not the code"]);
    assert!(undecided(&store.open(id).unwrap()).contains(&3));
}
