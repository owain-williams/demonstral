//! What the user draws on a screenshot to guide the reader. Kept apart from the image, which it
//! never changes.

use serde::{Deserialize, Serialize};

use crate::step::rewrite_text;

/// A place in an image, in whole pixels from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spot {
    pub x: u32,
    pub y: u32,
}

/// Part of an image, in whole pixels from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    pub fn right(&self) -> u32 {
        self.x.saturating_add(self.width)
    }

    pub fn bottom(&self) -> u32 {
        self.y.saturating_add(self.height)
    }

    /// The part that both have, if there is any.
    pub fn within(&self, other: &Self) -> Option<Self> {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let width = self.right().min(other.right()).checked_sub(x)?;
        let height = self.bottom().min(other.bottom()).checked_sub(y)?;
        (width > 0 && height > 0).then_some(Self {
            x,
            y,
            width,
            height,
        })
    }
}

/// Something drawn on an image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Mark {
    /// An outline around a part of the image.
    Highlight(Area),
    /// Points at `to`.
    Arrow { from: Spot, to: Spot },
    /// A text on a box whose top left corner is here, unless there is no room for it. It is not
    /// drawn while it is blank.
    Label { at: Spot, text: String },
}

/// Everything drawn on one image, in every step that uses it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Annotations {
    /// The only part of the image that is exported. All of it if there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<Area>,
    /// Later ones are drawn over earlier ones.
    pub marks: Vec<Mark>,
}

/// One of the annotations of an image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnnotationId {
    Crop,
    /// By its index.
    Mark(usize),
}

impl Annotations {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The text of every label, in order.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.marks.iter().filter_map(|mark| match mark {
            Mark::Label { text, .. } => Some(&**text),
            _ => None,
        })
    }

    fn texts_mut(&mut self) -> impl Iterator<Item = &mut String> {
        self.marks.iter_mut().filter_map(|mark| match mark {
            Mark::Label { text, .. } => Some(text),
            _ => None,
        })
    }

    /// Whether a label still has no text.
    pub fn has_blank_label(&self) -> bool {
        self.texts().any(str::is_empty)
    }

    /// Drops space around every text.
    pub(crate) fn tidy(&mut self) {
        for text in self.texts_mut() {
            *text = text.trim().into();
        }
    }

    /// Changes every text for which `rewrite` returns another.
    pub(crate) fn rewrite(&mut self, rewrite: &impl Fn(&str) -> Option<String>) {
        for text in self.texts_mut() {
            if let Some(new) = rewrite(text) {
                *text = new;
            }
        }
        self.tidy();
    }

    /// Does the same to an earlier version. A text in which `is_part` finds part of what is
    /// removed becomes that of the `later` version, or blank if it is not clear which one that is.
    pub(crate) fn rewrite_earlier(
        &mut self,
        rewrite: &impl Fn(&str) -> Option<String>,
        is_part: &impl Fn(&str) -> bool,
        later: Option<&Self>,
    ) {
        let later: Vec<_> = later
            .into_iter()
            .flat_map(Self::texts)
            .map(str::to_owned)
            .collect();
        let is_alike = self.texts().count() == later.len();
        for (index, text) in self.texts_mut().enumerate() {
            let later = later.get(index).filter(|_| is_alike);
            rewrite_text(text, rewrite, is_part, later);
        }
        self.tidy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_overlap_only_where_both_are() {
        let area = |x, y, width, height| Area {
            x,
            y,
            width,
            height,
        };
        let image = area(0, 0, 100, 50);
        assert_eq!(
            area(90, 40, 30, 5).within(&image),
            Some(area(90, 40, 10, 5))
        );
        assert_eq!(area(100, 0, 5, 5).within(&image), None);
        assert_eq!(area(120, 0, 5, 5).within(&image), None);
        assert_eq!(area(u32::MAX, 0, u32::MAX, 5).within(&image), None);
    }
}
