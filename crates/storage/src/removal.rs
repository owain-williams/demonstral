//! What is permanently removed from a session: deleted events, and what redaction covers.

use demonstral_engine::{CapturedText, Event};
use demonstral_model::{AssetId, EventId};
use demonstral_policy::MaskedArea;
use serde::{Deserialize, Serialize};

use crate::{ASSETS_DIR, journal::Asset};

/// Changes to the journal and the assets that destroy private content. Never contains any of
/// what it removes, because it stays in the workflow document until it is carried out.
///
/// Carrying out the same removal again changes nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Removal {
    /// Events that belonged to deleted steps.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) deleted_events: Vec<EventId>,
    /// In the order they were redacted, because a new image can itself be redacted again.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) redacted_images: Vec<RedactedImage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) redacted_texts: Vec<RedactedText>,
    /// The session's new name, if the old one contained a redacted text. Takes effect in its
    /// own document.
    #[serde(skip)]
    pub(crate) name: Option<String>,
}

/// An image that is replaced by a copy in which parts are covered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactedImage {
    pub old: AssetId,
    /// Never used before in this session.
    pub new: AssetId,
    pub areas: Vec<MaskedArea>,
}

/// A captured text and what the user put in its place, if anything.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactedText {
    pub event: EventId,
    pub which: CapturedText,
    pub replacement: Option<String>,
}

impl Removal {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Adds what was removed after this.
    pub fn then(&mut self, later: Self) {
        self.deleted_events.extend(later.deleted_events);
        self.deleted_events.sort();
        self.deleted_events.dedup();
        for image in later.redacted_images {
            if !self.redacted_images.contains(&image) {
                self.redacted_images.push(image);
            }
        }
        for text in later.redacted_texts {
            self.redacted_texts
                .retain(|earlier| (earlier.event, earlier.which) != (text.event, text.which));
            self.redacted_texts.push(text);
        }
        self.name = later.name.or(self.name.take());
    }

    /// Redacts an event. Returns whether that changed it.
    pub(crate) fn redact(&self, event: &mut Event) -> bool {
        let mut has_changed = false;
        for image in &self.redacted_images {
            has_changed |= event.replace_asset(image.old, image.new);
        }
        let id = event.id;
        let texts = self.redacted_texts.iter();
        for text in texts.filter(|text| text.event == id) {
            let is_done = event.redacted.contains(&text.which)
                && event.text(text.which) == text.replacement.as_deref();
            if !is_done {
                event.redact_text(text.which, text.replacement.clone());
                has_changed = true;
            }
        }
        has_changed
    }
}

impl RedactedImage {
    /// The new image as it is listed in the journal.
    pub(crate) fn asset(&self) -> Asset {
        Asset {
            id: self.new,
            path: format!("{ASSETS_DIR}/{}", self.file_name()),
            redacted: true,
        }
    }

    pub(crate) fn file_name(&self) -> String {
        format!("{}.png", self.new)
    }
}
