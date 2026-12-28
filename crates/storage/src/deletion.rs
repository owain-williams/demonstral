//! Permanently deleting a step with its private events and images.
//!
//! This changes several files, so it is first written down in `deletion.json`. Before that
//! file exists nothing has changed; from then on the step counts as deleted, whatever the
//! other files still say. The file goes last, once nothing of the step is left. If that is cut
//! short, whoever locks the session next finishes it.

use std::{fs, io, path::Path, time::SystemTime};

use demonstral_engine::SessionAction;
use demonstral_model::{EventId, StepId, Workflow};
use serde::{Deserialize, Serialize};

use crate::{
    ASSETS_DIR,
    document::{self, SessionRecord, to_ms},
    error::{Error, Result, While},
    files,
    journal::Journal,
    read_contents,
};

pub const DELETION_FILE: &str = "deletion.json";
const DELETION_VERSION: u32 = 1;
const DOING: &str = "remove the deleted step's files";

/// Holds IDs only, never anything that was captured or written.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deletion {
    step: StepId,
    /// The events that belong to this step only.
    events: Vec<EventId>,
    at_ms: u64,
}

impl Deletion {
    /// `None` if there is no such step.
    pub fn new(workflow: &Workflow, id: StepId) -> Option<Self> {
        let mut events = workflow.step(id)?.source_events.clone();
        let others = workflow.steps().iter().filter(|step| step.id != id);
        let shared: Vec<_> = others.flat_map(|step| &step.source_events).collect();
        events.retain(|event| !shared.contains(&event));
        Some(Self {
            step: id,
            events,
            at_ms: to_ms(SystemTime::now()),
        })
    }

    /// Returns once the deletion can no longer be lost. After an error it has not happened.
    pub fn commit(&self, dir: &Path) -> Result<()> {
        // An earlier one, of which only files are left to remove.
        let earlier = pending(dir)?;
        let written = self.write(dir);
        // It can be in place already if only syncing the folder failed.
        if written.is_err()
            && let Ok(Some(current)) = pending(dir)
            && current.step == self.step
            && !earlier.is_some_and(|earlier| earlier.write(dir).is_ok())
        {
            let _ = fs::remove_file(dir.join(DELETION_FILE));
        }
        written.doing("delete the step")
    }

    fn write(&self, dir: &Path) -> io::Result<()> {
        document::write(dir, DELETION_FILE, DELETION_VERSION, self)
    }

    /// The same, however often it is repeated.
    pub fn apply(&self, workflow: &mut Workflow, journal: &mut Journal) {
        workflow.remove_step(self.step);
        journal.forget(&self.events);
    }

    /// Like any other change, this returns an exported session to review.
    pub fn apply_to_record(&self, record: &mut SessionRecord) {
        let modified_at_ms = record.modified_at_ms.max(self.at_ms);
        if let Ok(edited) = record.after(SessionAction::Edit) {
            *record = edited;
        }
        record.modified_at_ms = modified_at_ms;
    }
}

/// The deletion that has not been finished, if any.
pub fn pending(dir: &Path) -> Result<Option<Deletion>> {
    if !dir.join(DELETION_FILE).exists() {
        return Ok(None);
    }
    document::read(dir, DELETION_FILE, DELETION_VERSION).map(Some)
}

/// Finishes a deletion that was cut short, if any. Needs the exclusive lock. Changes nothing
/// if the session cannot be read.
///
/// After an error the documents may still mention the step. Otherwise they do not, and the
/// session can be changed; what is returned is why some files could not be removed yet.
pub fn finish(dir: &Path) -> Result<Option<Error>> {
    let Some(deletion) = pending(dir)? else {
        return Ok(None);
    };
    let mut record = SessionRecord::read(dir)?;
    let (mut workflow, mut journal) = read_contents(dir, &record)?;
    deletion.apply(&mut workflow, &mut journal);
    deletion.apply_to_record(&mut record);

    // First, so that a changed session can never still be marked as exported.
    record.write(dir)?;
    // Before the journal, because steps that were never saved are made from its events.
    document::write_workflow(dir, &workflow)?;
    journal.replace(dir).doing(DOING)?;
    let removed = remove_unlisted_assets(dir, &journal)
        .and_then(|()| files::remove(&dir.join(DELETION_FILE)))
        .and_then(|()| files::sync_dir(dir));
    Ok(removed.doing(DOING).err())
}

/// Removes everything from the assets folder that the journal does not list. Besides the
/// images of a deleted step, that is any copy made of them, and any image that a crash kept
/// from being listed.
fn remove_unlisted_assets(dir: &Path, journal: &Journal) -> io::Result<()> {
    let assets = dir.join(ASSETS_DIR);
    let entries = match fs::read_dir(&assets) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let path = entry?.path();
        let is_listed = journal
            .assets
            .iter()
            .any(|asset| dir.join(&asset.path).starts_with(&path));
        if !is_listed {
            files::remove(&path)?;
        }
    }
    files::sync_dir(&assets)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeMap, fs::Permissions, os::unix::fs::PermissionsExt, path::PathBuf,
    };

    use demonstral_engine::{Action, SessionState};
    use demonstral_model::AssetId;

    use super::*;
    use crate::{Session, SessionId, SessionStore, files::crash, tests::ready_session};

    /// In the label, the instruction and the image of the second step.
    const SECRET: &str = "synthetic-secret";
    const DELETED: StepId = StepId(2);

    #[derive(Clone, Copy, Debug)]
    enum Ending {
        Finished,
        Exported,
        /// Its steps are not saved yet, and the last record is cut short.
        Abandoned,
    }

    /// Three steps. The second shares one image with the first and one with the third, and
    /// has one of its own.
    fn record(store: &SessionStore, ending: Ending) -> SessionId {
        let id = ready_session(store);
        let mut recording = store.start_recording(id).unwrap();
        let mut image = |content: &str| recording.save_image(content.as_bytes()).unwrap();
        let [first, private, last] = ["first", SECRET, "last"].map(&mut image);
        for (at_ms, label, evidence) in [
            (1, "one", vec![first]),
            (2, SECRET, vec![first, private, last]),
            (3, "three", vec![last]),
        ] {
            let label = Some(label.into());
            let action = Action::Checkpoint { label };
            recording.append(at_ms, action, evidence).unwrap();
        }
        if let Ending::Abandoned = ending {
            drop(recording);
            let journal = store.dir(id).join("journal.jsonl");
            let mut text = fs::read_to_string(&journal).unwrap();
            text.push_str(r#"{"record":"ev"#);
            fs::write(journal, text).unwrap();
        } else {
            recording.finish(9).unwrap();
        }
        if let Ending::Exported = ending {
            store.transition(id, SessionAction::Export).unwrap();
        }
        id
    }

    fn files_in(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files.extend(files_in(&path));
            } else {
                files.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
        files
    }

    fn names(dir: &Path) -> Vec<String> {
        let files = files_in(dir).into_keys();
        files
            .map(|path| path.strip_prefix(dir).unwrap().display().to_string())
            .collect()
    }

    fn contains_secret(dir: &Path) -> bool {
        let holds = |bytes: &[u8]| {
            bytes
                .windows(SECRET.len())
                .any(|at| at == SECRET.as_bytes())
        };
        files_in(dir).values().any(|content| holds(content))
    }

    fn ids(session: &Session) -> (Vec<u32>, Vec<u64>, Vec<u64>) {
        (
            session.workflow.steps().iter().map(|s| s.id.0).collect(),
            session.journal.events.iter().map(|e| e.id.0).collect(),
            session.journal.assets.iter().map(|a| a.id.0).collect(),
        )
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn everything_private_to_the_step_is_gone_and_the_rest_is_unchanged() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = record(&store, Ending::Finished);
        let dir = store.dir(id);
        // A copy that nothing lists.
        fs::create_dir(dir.join("assets/thumbnails")).unwrap();
        fs::write(dir.join("assets/thumbnails/asset-002.png"), SECRET).unwrap();
        let before = store.open(id).unwrap();
        let old_journal = fs::read_to_string(dir.join("journal.jsonl")).unwrap();
        assert!(contains_secret(&dir));

        let session = store.delete_step(id, DELETED).unwrap();
        assert_eq!(ids(&session), (vec![1, 3], vec![1, 3], vec![1, 3]));
        assert!(session.cleanup_problem.is_none());
        assert_eq!(session.missing_assets, []);
        assert!(session.size < before.size);
        assert_eq!(session.journal.lifecycle, before.journal.lifecycle);
        assert_eq!(session.journal.events[0], before.journal.events[0]);
        assert_eq!(session.journal.events[1], before.journal.events[2]);

        assert!(!contains_secret(&dir));
        assert_eq!(
            names(&dir),
            [
                "assets/asset-001.png",
                "assets/asset-003.png",
                "journal.jsonl",
                "session.json",
                "workflow.json"
            ]
        );
        let journal = fs::read_to_string(dir.join("journal.jsonl")).unwrap();
        let kept: Vec<_> = old_journal
            .lines()
            .filter(|line| !line.contains(SECRET) && !line.contains(r#""id":"asset-002""#))
            .collect();
        assert_eq!(journal.lines().collect::<Vec<_>>(), kept);

        // After a restart, and with a step added and saved.
        let store = SessionStore::new(root.path());
        let mut session = store.open(id).unwrap();
        assert_eq!(ids(&session), (vec![1, 3], vec![1, 3], vec![1, 3]));
        for asset in &session.journal.assets {
            assert!(store.read_image(id, asset).is_ok());
        }
        assert_eq!(session.workflow.add_step("New", vec![]), StepId(4));
        store.save_workflow(id, &session.workflow).unwrap();
        store.delete_step(id, StepId(4)).unwrap();
        let mut session = store.open(id).unwrap();
        assert_eq!(session.workflow.add_step("Newer", vec![]), StepId(5));
    }

    #[test]
    fn a_crash_leaves_a_finished_session_old_or_new() {
        crash_everywhere(Ending::Finished);
    }

    #[test]
    fn a_crash_leaves_an_exported_session_old_or_new() {
        crash_everywhere(Ending::Exported);
    }

    #[test]
    fn a_crash_leaves_an_abandoned_session_old_or_new() {
        crash_everywhere(Ending::Abandoned);
    }

    /// Crashes at every point in turn. Reopening must finish what was begun.
    fn crash_everywhere(ending: Ending) {
        let mut points = 0;
        let mut outcomes = Vec::new();
        loop {
            let root = tempfile::tempdir().unwrap();
            let store = SessionStore::new(root.path());
            let id = record(&store, ending);
            let dir = store.dir(id);
            let has_ended = crash::after(points, || store.delete_step(id, DELETED).unwrap());

            // A second crash while the first is being cleaned up.
            crash::after(points % 7, || store.open(id).unwrap());
            // What can be read does not depend on being able to write.
            set_mode(&dir, 0o500);
            let read_only = store.open(id).unwrap();
            set_mode(&dir, 0o700);
            let session = store.open(id).unwrap();
            let context = format!("{ending:?}, crash point {points}");
            assert_eq!(ids(&read_only), ids(&session), "{context}");
            assert_eq!(read_only.summary, session.summary, "{context}");
            assert_eq!(session.missing_assets, [], "{context}");
            assert!(session.cleanup_problem.is_none(), "{context}");
            let is_cut_short = matches!(ending, Ending::Abandoned);
            assert_eq!(session.journal.ignored_last_record, is_cut_short);
            let listed = store.list().unwrap().remove(0).summary.unwrap();
            assert_eq!(listed, session.summary, "{context}");

            let is_deleted = session.workflow.step(DELETED).is_none();
            let expected = if is_deleted {
                vec![1, 3]
            } else {
                vec![1, 2, 3]
            };
            let as_events: Vec<_> = expected.iter().map(|id| u64::from(*id)).collect();
            assert_eq!(
                ids(&session),
                (expected, as_events.clone(), as_events),
                "{context}"
            );
            assert_eq!(contains_secret(&dir), !is_deleted, "{context}");
            assert!(!dir.join(DELETION_FILE).exists(), "{context}");
            let state = match ending {
                Ending::Finished => SessionState::Review,
                Ending::Exported if is_deleted => SessionState::Review,
                Ending::Exported => SessionState::Completed,
                Ending::Abandoned => SessionState::Interrupted,
            };
            assert_eq!(session.summary.state, state, "{context}");

            outcomes.push(is_deleted);
            if has_ended.is_some() {
                break;
            }
            points += 1;
        }
        // Both states occur, and once the deletion has happened it stays.
        assert!(outcomes.is_sorted() && !outcomes[0], "{outcomes:?}");
        assert!(outcomes.iter().filter(|is_deleted| **is_deleted).count() > 10);
    }

    #[test]
    fn a_step_is_gone_even_if_its_files_cannot_be_removed_yet() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = record(&store, Ending::Finished);
        let dir = store.dir(id);
        set_mode(&dir.join("assets"), 0o500);
        let deleted = store.delete_step(id, DELETED).unwrap();
        for session in [deleted, store.open(id).unwrap()] {
            assert!(matches!(session.cleanup_problem, Some(Error::Io(..))));
            assert_eq!(ids(&session), (vec![1, 3], vec![1, 3], vec![1, 3]));
        }
        assert!(contains_secret(&dir));

        // The next change finishes it as well.
        set_mode(&dir.join("assets"), 0o700);
        let workflow = store.open(id).unwrap().workflow;
        store.save_workflow(id, &workflow).unwrap();
        assert!(!contains_secret(&dir) && !dir.join(DELETION_FILE).exists());
    }

    #[test]
    fn edits_and_deletions_are_saved_while_files_cannot_be_removed() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = record(&store, Ending::Finished);
        let dir = store.dir(id);
        set_mode(&dir.join("assets"), 0o500);
        let mut workflow = store.delete_step(id, DELETED).unwrap().workflow;

        workflow.set_goal("Written meanwhile");
        let saved = store.save_workflow(id, &workflow).unwrap();
        assert!(matches!(saved.cleanup_problem, Some(Error::Io(..))));
        let session = store.open(id).unwrap();
        assert_eq!(session.workflow, workflow);
        assert!(session.cleanup_problem.is_some());

        // It would return to review whenever it is opened, so it cannot be exported yet.
        assert!(store.transition(id, SessionAction::Export).is_err());
        assert_eq!(store.open(id).unwrap().summary.state, SessionState::Review);

        // A deletion that fails does not make it forget the files of the earlier one.
        set_mode(&dir, 0o500);
        assert!(store.delete_step(id, StepId(3)).is_err());
        set_mode(&dir, 0o700);
        assert!(dir.join(DELETION_FILE).exists());

        let session = store.delete_step(id, StepId(3)).unwrap();
        assert!(session.cleanup_problem.is_some());
        assert_eq!(ids(&session), (vec![1], vec![1], vec![1]));
        assert!(contains_secret(&dir));

        set_mode(&dir.join("assets"), 0o700);
        let saved = store.save_workflow(id, &session.workflow).unwrap();
        assert!(saved.cleanup_problem.is_none());
        assert!(!contains_secret(&dir) && !dir.join(DELETION_FILE).exists());
        assert_eq!(fs::read_dir(dir.join("assets")).unwrap().count(), 1);
        store.transition(id, SessionAction::Export).unwrap();
        let state = store.open(id).unwrap().summary.state;
        assert_eq!(state, SessionState::Completed);
    }

    #[test]
    fn a_deletion_that_cannot_be_saved_changes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = record(&store, Ending::Finished);
        let before = files_in(root.path());
        set_mode(&store.dir(id), 0o500);
        assert!(matches!(store.delete_step(id, DELETED), Err(Error::Io(..))));
        set_mode(&store.dir(id), 0o700);
        assert_eq!(files_in(root.path()), before);
        // Neither does deleting a step that does not exist.
        store.delete_step(id, StepId(9)).unwrap();
        assert_eq!(files_in(root.path()), before);
    }

    #[test]
    fn a_step_cannot_be_deleted_while_recording() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = ready_session(&store);
        let deleted = store.delete_step(id, StepId(1));
        assert!(matches!(deleted, Err(Error::WrongTime(_))));
        let _recording = store.start_recording(id).unwrap();
        let deleted = store.delete_step(id, StepId(1));
        assert!(matches!(deleted, Err(Error::InUse)));
    }

    #[test]
    fn a_damaged_or_newer_session_is_not_touched() {
        for (file, content) in [
            ("workflow.json", "{"),
            (DELETION_FILE, r#"{"schemaVersion": 99}"#),
        ] {
            let root = tempfile::tempdir().unwrap();
            let store = SessionStore::new(root.path());
            let id = record(&store, Ending::Finished);
            let dir = store.dir(id);
            let workflow = store.open(id).unwrap().workflow;
            Deletion::new(&workflow, DELETED)
                .unwrap()
                .commit(&dir)
                .unwrap();
            fs::write(dir.join(file), content).unwrap();
            let before = files_in(&dir);
            assert!(store.open(id).is_err());
            assert!(store.save_workflow(id, &workflow).is_err());
            assert!(store.delete_step(id, DELETED).is_err());
            assert_eq!(files_in(&dir), before, "{file}");
        }
    }

    #[test]
    fn an_event_that_another_step_describes_too_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path());
        let id = record(&store, Ending::Finished);
        let mut workflow = store.open(id).unwrap().workflow;
        let both = workflow.add_step("Both", vec![EventId(1), EventId(2)]);
        store.save_workflow(id, &workflow).unwrap();
        let session = store.delete_step(id, DELETED).unwrap();
        assert_eq!(ids(&session).1, [1, 2, 3]);
        let session = store.delete_step(id, both).unwrap();
        assert_eq!(ids(&session), (vec![1, 3], vec![1, 3], vec![1, 3]));
        assert_eq!(session.journal.assets[1].id, AssetId(3));
    }
}
