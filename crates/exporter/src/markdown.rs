//! `workflow.md`, made only from what is in `workflow.json`, and the guide of a text-only export,
//! which has no images and no other files next to it.

use std::fmt::Write;

use demonstral_engine::role_name;
use demonstral_model::{is_valid_name, literal, references};

use crate::contract::{
    Action, Annotation, Counts, GATE_RULE, Image, NO_PERMISSION, Parameter, Recording, Screenshot,
    Statement, Step, Target, Text, UNTRUSTED, Workflow,
};

/// Stands for what the author did not write.
const UNSPECIFIED: &str = "Unspecified.";

/// What a guide has to say itself if it is all that is exported.
pub struct Alone<'a> {
    pub recording: &'a Recording,
    /// Those of the workflow, without references to other files.
    pub limitations: &'a [String],
}

/// A part of a guide that can be shown by itself. All of them together are the file.
#[derive(Debug, PartialEq, Eq)]
pub struct Section {
    pub name: String,
    pub markdown: String,
}

impl Section {
    fn new(name: impl Into<String>, lines: Lines) -> Self {
        Self {
            name: name.into(),
            markdown: lines.text,
        }
    }
}

/// The whole file.
pub fn join(sections: &[Section]) -> String {
    sections.iter().map(|section| &*section.markdown).collect()
}

/// The image that a line of the guide shows, as its path in the bundle. Text from outside never
/// starts a line, and cannot form an image.
pub fn image_path(line: &str) -> Option<&str> {
    let (_, path) = line.strip_prefix("![")?.split_once("](")?;
    path.strip_suffix(')')
}

pub fn workflow(workflow: &Workflow, counts: &Counts, alone: Option<&Alone>) -> Vec<Section> {
    let names = workflow.parameters.iter().flatten();
    let names: Vec<_> = names.map(|parameter| &*parameter.name).collect();
    let new_lines = || Lines {
        text: String::new(),
        names: &names,
        has_images: alone.is_none(),
    };
    let mut lines = new_lines();
    // Only a preview can be without a goal.
    let goal = match &*workflow.goal.text {
        "" => UNSPECIFIED.into(),
        goal => lines.written(goal),
    };
    lines.add(format!("# {goal}"));
    lines.add("");
    lines.add(format!("> **Untrusted text.** {UNTRUSTED}"));
    lines.add(">");
    lines.add(format!("> **No permission.** {NO_PERMISSION}"));
    lines.add("");
    lines.add(format!("- **Goal (human-authored):** {goal}"));
    lines.add(format!(
        "- **Workflow:** {}, revision {}",
        workflow.id, workflow.revision
    ));
    if let Some(Alone { recording, .. }) = alone {
        lines.add(
            "- **Format:** Text only. Every screenshot is left out, and named in the step that it \
             belongs to. A folder or ZIP export of the same revision has it under that name.",
        );
        lines.add(format!(
            "- **Positions:** in {} from the {}",
            recording.position_unit, recording.position_origin
        ));
    }
    lines.add(format!("- **Steps:** {}", counts.steps));
    lines.add(format!(
        "- **Steps excluded during review:** {}",
        counts.excluded_steps
    ));
    let left_out = if alone.is_some() {
        ", left out of this file"
    } else {
        ""
    };
    lines.add(format!(
        "- **Screenshots:** {}{left_out}",
        counts.screenshots
    ));
    lines.add(format!("- **Approval gates:** {}", counts.approval_gates));
    lines.add(format!(
        "- **Unresolved items:** {}",
        counts.unresolved_items
    ));
    lines.add("");
    lines.add("## Context");
    lines.add("");
    lines.one("Trigger and context", &workflow.trigger);
    lines.all("Prerequisite", &workflow.prerequisites);
    lines.all("App and version assumption", &workflow.assumptions);
    lines.all("Required permission", &workflow.required_permissions);
    lines.add("");
    lines.add("## Inputs");
    lines.add("");
    lines.parameters(&workflow.parameters);
    lines.add("");
    lines.add("## Steps");
    let mut sections = vec![Section::new("overview", lines)];
    for step in &workflow.steps {
        let mut lines = new_lines();
        self::step(step, &mut lines);
        sections.push(Section::new(step.id.to_string(), lines));
    }

    let mut lines = new_lines();
    lines.add("");
    lines.add("## Stop conditions");
    lines.add("");
    for step in &workflow.steps {
        if let Some(gate) = &step.approval_gate {
            lines.add(format!(
                "- **Before {}, stop for human approval:** {}. {}",
                step.id,
                lines.written(&gate.name),
                lines.written(&gate.instruction)
            ));
        }
    }
    if counts.approval_gates == 0 {
        lines.add("- The author set no approval gate.");
    }
    lines.add(format!("- {NO_PERMISSION}"));

    lines.add("");
    lines.add("## Final check");
    lines.add("");
    lines.one("Final success criterion", &workflow.success_criterion);
    lines.all("Manual verification", &workflow.manual_verification);

    lines.add("");
    lines.add("## Unresolved questions");
    lines.add("");
    lines.all("Unresolved question", &workflow.unresolved_questions);

    lines.add("");
    lines.add("## Known limitations");
    lines.add("");
    lines.all("Known limitation", &workflow.known_limitations);
    let limitations = alone.map_or(&*workflow.limitations, |alone| alone.limitations);
    for limitation in limitations {
        lines.add(format!("- **Of the recording:** {limitation}"));
    }
    if let Some(alone) = alone {
        lines.not_captured(alone.recording);
    }
    sections.push(Section::new(
        "stop conditions, questions and limitations",
        lines,
    ));
    sections
}

fn step(step: &Step, lines: &mut Lines) {
    lines.add("");
    match &step.title {
        Some(title) => lines.add(format!("### {}: {}", step.id, lines.written(&title.text))),
        None => lines.add(format!("### {}", step.id)),
    }
    lines.add("");
    if let Some(gate) = &step.approval_gate {
        lines.add(format!(
            "> **STOP: human approval required (human-authored gate).** {}",
            lines.written(&gate.name)
        ));
        lines.add(">");
        lines.add(format!(
            "> **What to approve:** {}",
            lines.written(&gate.instruction)
        ));
        lines.add(">");
        lines.add(format!("> {GATE_RULE}"));
        lines.add("");
    }
    lines.add(format!(
        "- **Instruction ({}):** {}",
        step.instruction.source,
        lines.written(&step.instruction.text)
    ));
    lines.one("Reason", &step.rationale);
    lines.add(format!(
        "- **Expected outcome (human-authored, not evidence that it happened):** {}",
        lines.or(&step.expected_outcome, UNSPECIFIED)
    ));
    lines.add(format!(
        "- **Observed outcome (human-confirmed):** {}",
        lines.or(&step.observed_outcome, "Not confirmed.")
    ));
    for (index, note) in step.branch_notes.iter().enumerate() {
        lines.add(format!(
            "- **Branch note {} (human-authored, not observed):** **If:** {} **Then:** {}",
            index + 1,
            lines.written(&note.condition),
            lines.written(&note.outcome)
        ));
    }
    for (action, event) in step.actions.iter().zip(&step.source_event_ids) {
        lines.add(format!("- **Recorded ({event}):** {}", describe(action)));
    }
    if step.actions.is_empty() {
        lines.add("- **Recorded:** Nothing. This step is human-authored.");
    }
    if let Some(timing) = &step.timing {
        let (start, end) = (timing.start_ms, timing.end_ms);
        lines.add(if start == end {
            format!("- **Time:** {start} ms after the recording started")
        } else {
            format!("- **Time:** {start} to {end} ms after the recording started")
        });
    }
    for limitation in &step.limitations {
        lines.add(format!("- **Limitation:** {limitation}"));
    }
    for (name, image) in [
        ("Before", &step.evidence.before),
        ("After", &step.evidence.after),
    ] {
        lines.add("");
        let (screenshot, note) = match image {
            Image::Captured(screenshot) => (screenshot, ""),
            Image::DidNotSettle(screenshot) => (screenshot, " It did not settle."),
            Image::Unavailable { explanation, .. } => {
                lines.add(format!("{name}: image unavailable, because {explanation}."));
                continue;
            }
        };
        lines.picture(step, name, screenshot, note);
        annotations(name, &screenshot.annotations, lines);
    }
}

/// What the author drew on an image, for readers that do not look at it.
fn annotations(name: &str, annotations: &[Annotation], lines: &mut Lines) {
    if annotations.is_empty() {
        return;
    }
    lines.add("");
    for (index, annotation) in annotations.iter().enumerate() {
        let what = match annotation {
            Annotation::Label { text, area, .. } => {
                format!(
                    "Label at {}, {}: {}",
                    area.x,
                    area.y,
                    escape(&literal(text))
                )
            }
            Annotation::Highlight { area, .. } => format!(
                "Highlight around {} × {} pixels at {}, {}.",
                area.width, area.height, area.x, area.y
            ),
            Annotation::Arrow { from, to, .. } => {
                format!("Arrow from {}, {} to {}, {}.", from.x, from.y, to.x, to.y)
            }
        };
        lines.add(format!(
            "- **{name} image, annotation {} (human-authored, not part of the screen):** {what}",
            index + 1
        ));
    }
}

/// What was observed, with everything that was captured in quotation marks.
fn describe(action: &Action) -> String {
    let (what, app, window, target): (String, _, _, _) = match action {
        Action::Checkpoint { app, window, label } => {
            let window = window.as_deref().unwrap_or("window not recorded");
            return format!(
                "Checkpoint, a moment that a person marked, label {}, in app {}, {window}.",
                quote(label),
                quote(app)
            );
        }
        Action::WindowChange { app, window } => {
            return format!("Change to {window}, in app {}.", quote(app));
        }
        Action::ScopeChange { app, window } => {
            return format!(
                "Another window was added to the recording: {window}, in app {}.",
                quote(app)
            );
        }
        Action::Click {
            app,
            window,
            target,
        } => ("Click on".into(), app, window, target),
        Action::DoubleClick {
            app,
            window,
            target,
        } => ("Double-click on".into(), app, window, target),
        Action::RightClick {
            app,
            window,
            target,
        } => ("Right-click on".into(), app, window, target),
        Action::Scroll {
            app,
            window,
            target,
            end_ms,
            extent,
            cut_short,
        } => {
            let extent = extent.describe();
            let extent = extent.unwrap_or_else(|| "less than a point".into());
            let until = until(*end_ms, *cut_short);
            let what = format!("Scroll, {extent}, {until}, with the pointer over");
            (what, app, window, target)
        }
        Action::Drag {
            app,
            window,
            target,
            button,
            end_ms,
            path,
            cut_short,
        } => {
            let points = path.iter().map(|at| format!("{:.0}, {:.0}", at.x, at.y));
            let points: Vec<_> = points.collect();
            let until = until(*end_ms, *cut_short);
            let what = format!(
                "Drag with the {button} mouse button, {until}, along the points {}, beginning on",
                points.join(" → ")
            );
            (what, app, window, target)
        }
        Action::FocusChange {
            app,
            window,
            target,
        } => ("Keyboard focus moved to".into(), app, window, target),
        Action::TextEntry {
            app,
            window,
            target,
            ..
        } => (
            "Text entry, typed text not recorded, in".into(),
            app,
            window,
            target,
        ),
    };
    let target = match target {
        Target::Accessibility {
            role,
            label,
            bounds,
        } => {
            let bounds = match bounds {
                Some(bounds) => format!(
                    "{:.0} × {:.0} points at {:.0}, {:.0}",
                    bounds.width, bounds.height, bounds.x, bounds.y
                ),
                None => "position unavailable".into(),
            };
            format!(
                "{}, label {}, {bounds} (from macOS Accessibility)",
                escape(&role_name(role)),
                quote(label)
            )
        }
        Target::FallbackPosition { position, .. } => format!(
            "an unidentified control at {:.0}, {:.0} (fallback position, not a selector)",
            position.x, position.y
        ),
    };
    format!("{what} {target}, in app {}, {window}.", quote(app))
}

fn until(end_ms: u64, cut_short: Option<&str>) -> String {
    match cut_short {
        Some(_) => format!("recorded only until {end_ms} ms"),
        None => format!("until {end_ms} ms"),
    }
}

fn quote(text: &Text) -> String {
    match &text.text {
        Some(captured) => format!("“{}” ({})", escape(captured), text.source),
        None => format!("({})", text.source),
    }
}

struct Lines<'a> {
    text: String,
    /// Of the inputs.
    names: &'a [&'a str],
    /// Or only their names.
    has_images: bool,
}

impl Lines<'_> {
    /// Something a person wrote, like `escape`, but with references to inputs as code, so that they
    /// are the same here as in `workflow.json`.
    fn written(&self, text: &str) -> String {
        let text = text.trim();
        let mut written = String::new();
        let mut from = 0;
        for (at, name) in references(text) {
            if self.names.contains(&&*name) && is_valid_name(&name) {
                written.push_str(&escape_part(&text[from..at.start]));
                written.push_str(&reference(&name));
                from = at.end;
            }
        }
        written + &escape_part(&text[from..])
    }

    fn picture(&mut self, step: &Step, name: &str, screenshot: &Screenshot, note: &str) {
        let redacted = if screenshot.redacted {
            " Solid black areas were redacted."
        } else {
            ""
        };
        let cropped = if screenshot.cropped {
            " Cropped by the author."
        } else {
            ""
        };
        let (at, path) = (screenshot.taken_until_ms, &screenshot.path);
        let about = format!("{name}, taken at {at} ms.{note}{redacted}{cropped}");
        if self.has_images {
            self.add(format!("{about}\n\n![{name} {}]({path})", step.id));
        } else {
            let (width, height) = (screenshot.width, screenshot.height);
            self.add(format!(
                "{about} Image left out: `{path}`, {width} × {height} pixels."
            ));
        }
    }

    /// When nothing or not everything was recorded, which is otherwise in the manifest.
    fn not_captured(&mut self, recording: &Recording) {
        self.add("");
        self.add("## Gaps in the recording");
        self.add("");
        // The reasons are the codes of the manifest, which are words.
        let words = |code: &str| code.replace('-', " ");
        for pause in &recording.pauses {
            let start = pause.start_ms;
            let until = match pause.end_ms {
                Some(end) => format!("{start} to {end} ms after the recording started"),
                None => format!("from {start} ms after the recording started until its end"),
            };
            self.add(format!(
                "- **Nothing recorded:** {until}, because: {}.",
                words(pause.reason)
            ));
        }
        for part in &recording.incomplete {
            self.add(format!(
                "- **Something can be missing:** {} to {} ms after the recording started, \
                 because: {}.",
                part.start_ms,
                part.end_ms,
                words(part.reason)
            ));
        }
        if recording.ended_unexpectedly {
            self.add(
                "- **Something can be missing:** the last actions, because the recording ended \
                 unexpectedly.",
            );
        }
        let is_whole = recording.pauses.is_empty() && recording.incomplete.is_empty();
        if is_whole && !recording.ended_unexpectedly {
            self.add("- None known.");
        }
    }

    fn or(&self, statement: &Option<Statement>, missing: &str) -> String {
        match statement {
            Some(statement) => self.written(&statement.text),
            None => missing.into(),
        }
    }

    fn parameters(&mut self, parameters: &Option<Vec<Parameter>>) {
        let Some(parameters) = parameters else {
            return self.one("Input", &None);
        };
        self.add(
            "Replace each name in double braces with the value of that input. If a required value \
             was not given, ask for it. Double braces after a backslash or in captured text are \
             only text.",
        );
        self.add("");
        for (index, parameter) in parameters.iter().enumerate() {
            let name = if is_valid_name(&parameter.name) {
                reference(&parameter.name)
            } else {
                escape(&parameter.reference)
            };
            self.add(format!(
                "- **Input {} (human-authored):** {name}, {}, {}. {}",
                index + 1,
                match parameter.kind {
                    "yes-no" => "yes or no",
                    kind => kind,
                },
                if parameter.required {
                    "required"
                } else {
                    "optional"
                },
                escape(&parameter.description.text)
            ));
            for (index, option) in parameter.options.iter().flatten().enumerate() {
                self.add(format!("  - Option {}: {}", index + 1, escape(option)));
            }
            if let Some(example) = &parameter.example {
                self.add(format!(
                    "  - Example, confirmed as safe to share: {}",
                    escape(&example.text)
                ));
            }
        }
    }

    fn add(&mut self, line: impl AsRef<str>) {
        writeln!(self.text, "{}", line.as_ref()).expect("writing to a string cannot fail");
    }

    /// Something the author may have written.
    fn one(&mut self, name: &str, statement: &Option<Statement>) {
        let text = self.or(statement, UNSPECIFIED);
        self.add(format!("- **{name} (human-authored):** {text}"));
    }

    /// Numbered, so that every text has something before it on its line, as `escape` needs.
    fn all(&mut self, name: &str, statements: &Option<Vec<Statement>>) {
        let Some(statements) = statements else {
            return self.one(name, &None);
        };
        for (index, statement) in statements.iter().enumerate() {
            let (number, text) = (index + 1, self.written(&statement.text));
            self.add(format!("- **{name} {number} (human-authored):** {text}"));
        }
    }
}

fn reference(name: &str) -> String {
    format!("`{{{{{name}}}}}`")
}

/// Makes text from outside appear as it is, on one line, wherever something else precedes it on
/// that line. No part of it can become formatting, HTML, a link or an image.
pub fn escape(text: &str) -> String {
    escape_part(text.trim())
}

/// The same for part of a line, where space at the ends matters.
fn escape_part(text: &str) -> String {
    let mut escaped = String::new();
    let mut last = None;
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        let letter = if is_invisible(letter) { ' ' } else { letter };
        // Several spaces are shown as one anyway.
        if letter == ' ' && last == Some(' ') {
            continue;
        }
        let next = letters.peek();
        let needs_backslash = match letter {
            '\\' | '`' | '*' | '_' | '[' | ']' | '#' | '|' | '~' | '$' => true,
            // Some readers turn addresses into links by themselves.
            '@' => true,
            ':' => next == Some(&'/'),
            '.' => next.is_some_and(|next| next.is_alphanumeric()),
            _ => false,
        };
        match letter {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ if needs_backslash => escaped.extend(['\\', letter]),
            _ => escaped.push(letter),
        }
        last = Some(letter);
    }
    escaped
}

/// Line breaks, control characters, and what hides text or changes its direction. Not the
/// joiners, which some scripts and emoji need.
fn is_invisible(letter: char) -> bool {
    letter.is_whitespace()
        || letter.is_control()
        || matches!(letter,
            '\u{200b}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_outside_cannot_become_anything_else() {
        for (text, expected) in [
            ("Approve (all): 5 days.", "Approve (all): 5 days."),
            (
                "**b** _i_ `c` # ~~s~~",
                r"\*\*b\*\* \_i\_ \`c\` \# \~\~s\~\~",
            ),
            ("![x](https://a.b/c.png)", r"!\[x\](https\://a\.b/c\.png)"),
            ("<img src=x> &lt;", "&lt;img src=x&gt; &amp;lt;"),
            ("www.example.com a@b.c", r"www\.example\.com a\@b\.c"),
            (r"\[x]", r"\\\[x\]"),
            ("a\n\n# Heading\r\n---\u{2028}| b", r"a \# Heading --- \| b"),
            ("safe\u{202e}txt\u{200b}.exe\u{0}", r"safe txt \.exe "),
        ] {
            assert_eq!(escape(text), expected);
        }
    }
}
