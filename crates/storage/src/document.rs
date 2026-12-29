//! Versioned JSON documents, and the two in a session folder: `session.json` and
//! `workflow.json`. Each starts with its own schema version.

use std::{
    fs, io,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use demonstral_engine::{Event, Interruption, SessionAction, SessionState};
use demonstral_model::Workflow;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    SessionId,
    error::{Error, Result, While},
    files,
    removal::Removal,
};

/// Version of the session folder: `session.json`, the journal and the asset layout.
/// Version 2 added lifecycle records to the journal, and version 3 clicks and records of
/// incomplete stretches, version 4 screenshots of clicks, and version 5 redacted texts and
/// images, version 6 text entries and changes of focus, and version 7 changes of window and scope.
const SESSION_VERSION: u32 = 7;
/// Version 2 added review decisions, outcomes, rationales and approval gates to steps, and
/// version 3 the events that are being deleted, version 4 the texts and images that are being
/// redacted, version 5 the revision and the final privacy confirmation, version 6 the details of
/// the workflow and branch notes, version 7 steps where text was entered, version 8 named inputs,
/// and version 9 annotations of images.
const WORKFLOW_VERSION: u32 = 9;

const SESSION_FILE: &str = "session.json";
const WORKFLOW_FILE: &str = "workflow.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    pub id: SessionId,
    pub name: String,
    created_at_ms: u64,
    pub modified_at_ms: u64,
    pub state: SessionState,
    /// Set once if recording ended unexpectedly, and kept through review and export.
    pub interruption: Option<Interruption>,
}

impl SessionRecord {
    pub fn new(name: String) -> Self {
        let now = to_ms(SystemTime::now());
        Self {
            id: SessionId::random(),
            name,
            created_at_ms: now,
            modified_at_ms: now,
            state: SessionState::Draft,
            interruption: None,
        }
    }

    /// The record after `action`, not yet saved.
    pub fn after(&self, action: SessionAction) -> Result<Self> {
        let mut next = self.clone();
        next.state = self.state.after(action)?;
        next.modified_at_ms = to_ms(SystemTime::now());
        if let SessionAction::Interrupt(cause) = action {
            next.interruption = Some(cause);
        }
        Ok(next)
    }

    pub fn read(dir: &Path) -> Result<Self> {
        let record: Self = read(dir, SESSION_FILE, SESSION_VERSION)?;
        if dir.file_name() != Some(record.id.to_string().as_ref()) {
            return Err(Error::Damaged(format!(
                "{SESSION_FILE} belongs to another session"
            )));
        }
        Ok(record)
    }

    pub fn write(&self, dir: &Path) -> Result<()> {
        write(dir, SESSION_FILE, SESSION_VERSION, self).doing("save the session")
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDocument {
    #[serde(flatten)]
    pub workflow: Workflow,
    /// What may still be in the journal and the assets. It counts as gone from the moment it is
    /// listed here. Empty once it really is.
    #[serde(flatten)]
    pub removal: Removal,
}

pub fn read_workflow(dir: &Path) -> Result<WorkflowDocument> {
    let document: WorkflowDocument = read(dir, WORKFLOW_FILE, WORKFLOW_VERSION)?;
    if let Some(id) = document.workflow.conflicting_id() {
        return Err(Error::Damaged(format!(
            "{WORKFLOW_FILE} has conflicting step IDs ({id})"
        )));
    }
    Ok(document)
}

pub fn write_workflow(dir: &Path, document: &WorkflowDocument) -> Result<()> {
    write(dir, WORKFLOW_FILE, WORKFLOW_VERSION, document).doing("save the steps")
}

impl From<Workflow> for WorkflowDocument {
    fn from(workflow: Workflow) -> Self {
        Self {
            workflow,
            removal: Removal::default(),
        }
    }
}

/// Gives each recorded event a step, unless the workflow has had steps before. The result
/// depends on nothing else, so it is the same however often it is repeated before it is saved.
pub fn add_recorded_steps(workflow: &mut Workflow, events: &[Event]) {
    if !workflow.has_had_steps() {
        for event in events {
            match event.action.instruction() {
                Some(instruction) => workflow.add_step(instruction, vec![event.id]),
                None => workflow.add_text_entry(vec![event.id]),
            };
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Versioned<T> {
    schema_version: u32,
    #[serde(flatten)]
    content: T,
}

pub fn read<T: DeserializeOwned>(dir: &Path, name: &str, supported: u32) -> Result<T> {
    let bytes = match fs::read(dir.join(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(Error::Damaged(format!("{name} is missing")));
        }
        result => result.doing("read the session")?,
    };
    // The version comes first: a newer document need not have the shape we expect.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Version {
        schema_version: u32,
    }
    let Version { schema_version } =
        serde_json::from_slice(&bytes).map_err(|error| unreadable(name, &error))?;
    if schema_version > supported {
        return Err(Error::NewerVersion {
            found: schema_version,
            supported,
        });
    }
    if schema_version == 0 {
        return Err(Error::Damaged(format!("{name} has no valid version")));
    }
    let document: Versioned<T> =
        serde_json::from_slice(&bytes).map_err(|error| unreadable(name, &error))?;
    Ok(document.content)
}

pub fn write<T: Serialize>(dir: &Path, name: &str, version: u32, content: &T) -> io::Result<()> {
    let mut json = serde_json::to_vec_pretty(&Versioned {
        schema_version: version,
        content,
    })?;
    json.push(b'\n');
    files::replace(dir, name, &json)
}

/// Gives only the position: serde's own message can quote the user's text.
fn unreadable(name: &str, error: &serde_json::Error) -> Error {
    Error::Damaged(format!("{name} is not readable at line {}", error.line()))
}

pub fn to_ms(time: SystemTime) -> u64 {
    let since_epoch = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}

pub fn from_ms(ms: u64) -> SystemTime {
    UNIX_EPOCH
        .checked_add(Duration::from_millis(ms))
        .unwrap_or(UNIX_EPOCH)
}
