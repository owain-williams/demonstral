//! Checks a finished bundle as its reader would: from its files, not from how they were made.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Component, Path},
    sync::LazyLock,
};

use demonstral_model::{EventId, StepId, references};
use jsonschema::Validator;
use serde_json::Value;

use crate::{Error, build::Built, markdown};

/// What is wrong with a bundle, and with which part of it. Never quotes captured or authored
/// text.
#[derive(Debug, PartialEq, Eq)]
pub struct Problem {
    item: String,
    what: String,
}

impl Problem {
    pub fn new(item: impl Into<String>, what: impl Into<String>) -> Self {
        Self {
            item: item.into(),
            what: what.into(),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.item, self.what)
    }
}

impl From<Problem> for Error {
    fn from(problem: Problem) -> Self {
        Self::Invalid(problem)
    }
}

type Result<T = ()> = std::result::Result<T, Problem>;

struct Schemas {
    manifest: Validator,
    workflow: Validator,
    event: Validator,
}

/// The committed ones, which are also what readers get.
static SCHEMAS: LazyLock<Schemas> = LazyLock::new(|| {
    let schema = |text| {
        let schema = serde_json::from_str(text).expect("the schemas are JSON");
        jsonschema::draft202012::new(&schema).expect("the schemas are valid")
    };
    Schemas {
        manifest: schema(include_str!(
            "../../../schemas/bundle/1.0/manifest.schema.json"
        )),
        workflow: schema(include_str!(
            "../../../schemas/bundle/1.0/workflow.schema.json"
        )),
        event: schema(include_str!(
            "../../../schemas/bundle/1.0/event.schema.json"
        )),
    }
});

/// The parts of a bundle that refer to each other.
pub struct Contents {
    pub manifest: Value,
    pub workflow: Value,
    pub events: Vec<Value>,
    pub guide: String,
    /// The text-only export.
    pub text: String,
}

impl Contents {
    pub fn read(built: &Built) -> Result<Self> {
        let json = |name: &str, content: &[u8]| {
            serde_json::from_slice(content).map_err(|_| Problem::new(name, "is not readable"))
        };
        let lines = built.events.split(|byte| *byte == b'\n');
        Ok(Self {
            manifest: json("manifest.json", &built.manifest)?,
            workflow: json("workflow.json", &built.workflow)?,
            events: lines
                .filter(|line| !line.is_empty())
                .map(|line| json("events.jsonl", line))
                .collect::<Result<_>>()?,
            guide: markdown::join(&built.guide),
            text: markdown::join(&built.text),
        })
    }

    /// Finds the first problem. The schemas come first, so everything after them can rely on
    /// the form of what it reads.
    pub fn check(&self) -> Result {
        self.check_schemas()?;
        self.check_steps_and_events()?;
        self.check_parameters()?;
        self.check_images()?;
        self.check_manifest()
    }

    fn check_schemas(&self) -> Result {
        if let Some(at) = first_error(&SCHEMAS.manifest, &self.manifest) {
            let what = format!("does not follow its schema, at {at}");
            return Err(Problem::new("manifest.json", what));
        }
        if let Some(at) = first_error(&SCHEMAS.workflow, &self.workflow) {
            let what = format!("does not follow the schema of workflow.json, at {at}");
            let index = at.strip_prefix("/steps/").and_then(|rest| {
                let index = rest.split('/').next()?;
                index.parse::<usize>().ok()
            });
            let item = index.map_or("The workflow".into(), |index| {
                // The ID itself can be what is wrong.
                let id = self.workflow["steps"][index]["id"].as_str();
                let id = id.and_then(|id| id.parse::<StepId>().ok());
                id.map_or(format!("Step number {}", index + 1), |id| id.to_string())
            });
            return Err(Problem::new(item, what));
        }
        for (index, event) in self.events.iter().enumerate() {
            if let Some(at) = first_error(&SCHEMAS.event, event) {
                let what = format!("does not follow the schema of events.jsonl, at {at}");
                let id = event["id"].as_str();
                let id = id.and_then(|id| id.parse::<EventId>().ok());
                let item = id.map_or(format!("Event number {}", index + 1), |id| id.to_string());
                return Err(Problem::new(item, what));
            }
        }
        Ok(())
    }

    fn steps(&self) -> &[Value] {
        self.workflow["steps"].as_array().map_or(&[], Vec::as_slice)
    }

    fn check_steps_and_events(&self) -> Result {
        let mut events: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut last: Option<EventId> = None;
        for event in &self.events {
            let id = text(&event["id"]);
            if events.insert(id, texts(&event["stepIds"])).is_some() {
                return Err(Problem::new(id, "is there twice"));
            }
            let number = id.parse().ok();
            if number <= last {
                return Err(Problem::new(id, "is out of order"));
            }
            last = number;
        }

        let mut ids = BTreeSet::new();
        for (index, step) in self.steps().iter().enumerate() {
            let id = text(&step["id"]);
            if !ids.insert(id) {
                return Err(Problem::new(id, "is there twice"));
            }
            if step["position"] != index + 1 {
                return Err(Problem::new(id, "has the wrong position"));
            }
            let sources = texts(&step["sourceEventIds"]);
            if step["actions"].as_array().map(Vec::len) != Some(sources.len()) {
                return Err(Problem::new(id, "does not have one action for each event"));
            }
            for source in sources {
                let Some(steps) = events.get(source) else {
                    let what = format!("refers to {source}, which is not in the bundle");
                    return Err(Problem::new(id, what));
                };
                if !steps.contains(id) {
                    let what = format!("refers to {source}, which does not refer back");
                    return Err(Problem::new(id, what));
                }
            }
        }
        for (event, steps) in events {
            for id in steps {
                let mut all = self.steps().iter();
                let step = all.find(|step| step["id"] == id);
                if !step.is_some_and(|step| texts(&step["sourceEventIds"]).contains(event)) {
                    let what = format!("refers to {id}, which does not refer back");
                    return Err(Problem::new(event, what));
                }
            }
        }
        Ok(())
    }

    /// No two inputs have the same name, and every `{{name}}` that a person wrote is one.
    fn check_parameters(&self) -> Result {
        let mut names = BTreeSet::new();
        let mut all = BTreeSet::new();
        let parameters = self.workflow["parameters"].as_array();
        for (index, parameter) in parameters.into_iter().flatten().enumerate() {
            let (item, name) = (
                format!("Input number {}", index + 1),
                text(&parameter["name"]),
            );
            if !all.insert(name.to_lowercase()) {
                return Err(Problem::new(item, "has the same name as another"));
            }
            if text(&parameter["reference"]) != format!("{{{{{name}}}}}") {
                return Err(Problem::new(item, "has a reference that is not its name"));
            }
            names.insert(name);
        }
        let check = |item: &str, of: &Value, keys: &[&str]| {
            for key in keys {
                let is_unknown = |text: &str| {
                    let mut found = references(text).into_iter();
                    found.any(|(_, name)| !names.contains(&*name))
                };
                if any_text(&of[key], &is_unknown) {
                    let what = format!("refers to an unknown input, in {key}");
                    return Err(Problem::new(item, what));
                }
            }
            Ok(())
        };
        check(
            "The workflow",
            &self.workflow,
            &[
                "goal",
                "trigger",
                "prerequisites",
                "assumptions",
                "requiredPermissions",
                "successCriterion",
                "manualVerification",
                "unresolvedQuestions",
                "knownLimitations",
            ],
        )?;
        for step in self.steps() {
            // Not in what was captured, which only looks like it.
            let keys = [
                "title",
                "instruction",
                "rationale",
                "approvalGate",
                "expectedOutcome",
                "observedOutcome",
                "branchNotes",
            ];
            check(text(&step["id"]), step, &keys)?;
        }
        Ok(())
    }

    /// Every reference leads to a listed file, and every listed image is used.
    fn check_images(&self) -> Result {
        let mut listed = BTreeSet::new();
        let files = self.manifest["files"].as_array();
        for (index, file) in files.into_iter().flatten().enumerate() {
            let path = text(&file["path"]);
            if !is_safe(path) {
                let item = format!("File number {} in manifest.json", index + 1);
                return Err(Problem::new(item, "has an unsafe path"));
            }
            if !listed.insert(path) {
                return Err(Problem::new(path, "is listed twice"));
            }
        }
        let mut used = BTreeSet::new();
        for step in self.steps() {
            for side in ["before", "after"] {
                let path = &step["evidence"][side]["path"];
                let Some(path) = path.as_str() else {
                    continue;
                };
                let item = || format!("The image from {side} {}", text(&step["id"]));
                if !is_safe(path) {
                    return Err(Problem::new(item(), "has an unsafe path"));
                }
                if !listed.contains(path) {
                    return Err(Problem::new(item(), "is not in the bundle"));
                }
                used.insert(path);
            }
        }
        let linked: BTreeSet<_> = self
            .guide
            .lines()
            .filter_map(markdown::image_path)
            .collect();
        if linked.iter().any(|path| !used.contains(path)) {
            return Err(Problem::new("workflow.md", "refers to an unknown image"));
        }
        if self
            .text
            .lines()
            .any(|line| markdown::image_path(line).is_some())
        {
            return Err(Problem::new("The text-only file", "refers to an image"));
        }
        for path in &used {
            if !linked.contains(path) {
                return Err(Problem::new(*path, "is missing from workflow.md"));
            }
            if !self.text.contains(&format!("`{path}`")) {
                return Err(Problem::new(*path, "is not named in the text-only file"));
            }
        }
        for name in ["workflow.json", "workflow.md", "events.jsonl"] {
            if !listed.remove(name) {
                return Err(Problem::new(name, "is not listed in manifest.json"));
            }
        }
        match listed.difference(&used).next() {
            Some(path) => Err(Problem::new(*path, "belongs to no step")),
            None => Ok(()),
        }
    }

    fn check_manifest(&self) -> Result {
        let (manifest, workflow) = (&self.manifest, &self.workflow);
        let counts = &manifest["counts"];
        let gates = self.steps().iter();
        let gates = gates.filter(|step| step["approvalRequired"] == true);
        let files = manifest["files"].as_array().into_iter().flatten();
        let images = files.filter(|file| text(&file["path"]).starts_with("screenshots/"));
        let is_right = [
            ("the workflow ID", manifest["workflowId"] == workflow["id"]),
            (
                "the revision",
                manifest["workflowRevision"] == workflow["revision"],
            ),
            ("the number of steps", counts["steps"] == self.steps().len()),
            (
                "the number of excluded steps",
                counts["excludedSteps"] == workflow["excludedSteps"],
            ),
            (
                "the number of approval gates",
                counts["approvalGates"] == gates.count(),
            ),
            (
                "the number of unresolved items",
                counts["unresolvedItems"]
                    == workflow["unresolvedQuestions"]
                        .as_array()
                        .map_or(0, Vec::len),
            ),
            (
                "the number of screenshots",
                counts["screenshots"] == images.count(),
            ),
        ];
        match is_right.into_iter().find(|(_, is_right)| !is_right) {
            Some((what, _)) => Err(Problem::new(
                "manifest.json",
                format!("does not agree with the other files on {what}"),
            )),
            None => Ok(()),
        }
    }
}

/// Where a document does not follow its schema. Property names are Demonstral's own, so this
/// never holds captured text. The full message would.
fn first_error(schema: &Validator, value: &Value) -> Option<String> {
    let error = schema.iter_errors(value).next()?;
    let at = error.instance_path().to_string();
    Some(if at.is_empty() { "/".into() } else { at })
}

/// Whether a path stays inside the bundle on any system.
fn is_safe(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '\0'])
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

/// Whether this is true of any text in a value.
fn any_text(value: &Value, is: &impl Fn(&str) -> bool) -> bool {
    match value {
        Value::String(text) => is(text),
        Value::Array(values) => values.iter().any(|value| any_text(value, is)),
        Value::Object(values) => values.values().any(|value| any_text(value, is)),
        _ => false,
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn texts(value: &Value) -> BTreeSet<&str> {
    let all = value.as_array().into_iter().flatten();
    all.filter_map(Value::as_str).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_out_of_the_bundle_are_unsafe() {
        for path in ["workflow.md", "screenshots/step-001-before.png"] {
            assert!(is_safe(path), "{path}");
        }
        for path in ["", "/etc/hosts", "../x", "a/../../x", "./x", r"a\b", "C:x"] {
            assert!(!is_safe(path), "{path}");
        }
    }
}
