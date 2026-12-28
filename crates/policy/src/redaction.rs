//! Redaction: covering parts of an image, and removing captured text.

use serde::{Deserialize, Serialize};

/// Stands in for a removed text where something has to be, such as inside an instruction.
const REMOVED: &str = "[removed]";
/// Used where the usual one would contain the very text that is removed.
const REMOVED_PLAIN: &str = "—";
/// Texts up to this long are too common inside other words to be replaced there.
const SHORT: usize = 3;

/// Part of an image to cover, in whole pixels from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaskedArea {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Replaces every pixel in these areas with opaque black. Nothing of what was there remains, not
/// even how see-through it was. Works on rows of 4 bytes per pixel with alpha last, in either
/// order of colours. Ignores what lies outside the image.
pub fn mask(pixels: &mut [u8], width: u32, areas: &[MaskedArea]) {
    let row_length = width as usize * 4;
    if row_length == 0 {
        return;
    }
    for area in areas {
        let left = area.x.min(width) as usize * 4;
        let right = area.x.saturating_add(area.width).min(width) as usize * 4;
        let rows = pixels.chunks_exact_mut(row_length);
        for row in rows.skip(area.y as usize).take(area.height as usize) {
            for pixel in row[left..right].as_chunks_mut::<4>().0 {
                *pixel = [0, 0, 0, 255];
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedactionRefused {
    /// There is no text to remove.
    Nothing,
    /// The original would still be there.
    ReplacementContainsOriginal,
}

/// Removes one text wherever it occurs, or replaces it.
///
/// Deliberately has no `Debug`, so that the text cannot end up in a log.
pub struct TextRedaction {
    original: String,
    /// `None` to remove it.
    replacement: Option<String>,
}

impl TextRedaction {
    /// A blank replacement counts as none.
    pub fn new(original: &str, replacement: &str) -> Result<Self, RedactionRefused> {
        let original = original.trim();
        if original.is_empty() {
            return Err(RedactionRefused::Nothing);
        }
        let replacement = replacement.trim();
        if find(replacement, original).is_some() {
            return Err(RedactionRefused::ReplacementContainsOriginal);
        }
        Ok(Self {
            original: original.into(),
            replacement: (!replacement.is_empty()).then(|| replacement.into()),
        })
    }

    pub fn replacement(&self) -> Option<&str> {
        self.replacement.as_deref()
    }

    /// Whether the original is all there is to this text.
    pub fn covers(&self, text: &str) -> bool {
        let text = text.trim();
        find(text, &self.original) == Some((0, text.len()))
    }

    /// Whether a text has at least half of the original in one piece, but never less than three
    /// characters of it. Such a text can be a version from while the original was being typed.
    pub fn is_partly_in(&self, text: &str) -> bool {
        let original: Vec<char> = self.original.chars().collect();
        let length = original.len().div_ceil(2).max(SHORT);
        original.windows(length).any(|part| {
            let part: String = part.iter().collect();
            find_anywhere(text, &part, false).is_some()
        })
    }

    /// The text without the original, or `None` if it does not contain it. An original of up to
    /// three characters is found only as a word of its own: "OK" is not part of "BOOK".
    pub fn apply(&self, text: &str) -> Option<String> {
        find(text, &self.original)?;
        let removed = if find(REMOVED, &self.original).is_none() {
            REMOVED
        } else {
            REMOVED_PLAIN
        };
        let by = self.replacement.as_deref().unwrap_or(removed);
        let mut text = replace(text, &self.original, by);
        // What was around it can form the original again together with the replacement.
        if find(&text, &self.original).is_some() {
            text = replace(&text, &self.original, removed);
        }
        Some(text)
    }
}

fn replace(text: &str, original: &str, by: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some((start, end)) = find(rest, original) {
        result.push_str(&rest[..start]);
        result.push_str(by);
        rest = &rest[end..];
    }
    result.push_str(rest);
    result
}

/// Where a text occurs first, as start and end. All white space counts as the same, because text
/// fields turn line breaks into spaces. The backslash that instructions have before `{{` in a
/// captured text is passed over, because it is not part of the original.
fn find(text: &str, wanted: &str) -> Option<(usize, usize)> {
    find_anywhere(text, wanted, wanted.chars().count() <= SHORT)
}

fn find_anywhere(text: &str, wanted: &str, must_be_word: bool) -> Option<(usize, usize)> {
    let is_same = |a: char, b: char| a == b || a.is_whitespace() && b.is_whitespace();
    text.char_indices().find_map(|(start, _)| {
        let mut found = text[start..].char_indices();
        for wanted in wanted.chars() {
            let (at, mut letter) = found.next()?;
            if letter == '\\' && wanted != '\\' && text[start + at..].starts_with("\\{{") {
                letter = found.next()?.1;
            }
            if !is_same(letter, wanted) {
                return None;
            }
        }
        let end = start + found.offset();
        let is_letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let is_in_word =
            is_letter(text[..start].chars().next_back()) || is_letter(text[end..].chars().next());
        (!must_be_word || !is_in_word).then_some((start, end))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redact(original: &str, replacement: &str, text: &str) -> Option<String> {
        let Ok(redaction) = TextRedaction::new(original, replacement) else {
            panic!("refused");
        };
        redaction.apply(text)
    }

    #[test]
    fn masked_pixels_are_solid_and_the_rest_is_untouched() {
        // Partly see-through, 4 by 3.
        let mut pixels = [9, 8, 7, 100].repeat(12);
        let area = |x, y, width, height| MaskedArea {
            x,
            y,
            width,
            height,
        };
        // The second extends beyond the image, and the last is outside it.
        let areas = [
            area(1, 0, 2, 1),
            area(3, 2, u32::MAX, u32::MAX),
            area(9, 9, 2, 2),
        ];
        mask(&mut pixels, 4, &areas);
        let (o, b) = ([9, 8, 7, 100], [0, 0, 0, 255]);
        assert_eq!(
            pixels,
            [[o, b, b, o], [o, o, o, o], [o, o, o, b]].concat().concat()
        );
    }

    #[test]
    fn a_text_is_replaced_wherever_it_occurs() {
        let text = "Click “Jane Doe” (button), then Jane\nDoe's file";
        assert_eq!(
            redact(" Jane Doe ", "Customer", text).unwrap(),
            "Click “Customer” (button), then Customer's file"
        );
        assert_eq!(
            redact("Jane Doe", " ", text).unwrap(),
            "Click “[removed]” (button), then [removed]'s file"
        );
        assert_eq!(redact("Jane Doe", "", "John Doe"), None);
        assert_eq!(redact("1234", "", "ID12345").unwrap(), "ID[removed]5");
    }

    #[test]
    fn a_text_is_found_despite_escaped_braces() {
        for (original, text) in [
            ("{{key 1}}", r"Click “\{{key 1}}” (button)"),
            ("Jane {{key}} Doe", r"Click “Jane \{{key}} Doe” (button)"),
            ("{{{key}}}", r"Click “{\{{key}}}” (button)"),
            (r"a\{{key}}", r"Click “a\{{key}}” (button)"),
        ] {
            let redacted = redact(original, "", text);
            assert_eq!(redacted.as_deref(), Some("Click “[removed]” (button)"));
        }
    }

    #[test]
    fn a_short_text_is_only_replaced_as_a_word() {
        assert_eq!(redact("OK", "Yes", "BOOK, OK?").unwrap(), "BOOK, Yes?");
        assert_eq!(redact("OK", "Yes", "BOOK"), None);
        assert_eq!(redact("é", "", "café é").unwrap(), "café [removed]");
    }

    #[test]
    fn the_original_never_comes_back() {
        for (original, replacement, text) in [
            ("removed", "", "It is removed"),
            ("—", "", "a — b"),
            ("abcd", "cd", "ababcd"),
        ] {
            let result = redact(original, replacement, text).unwrap();
            assert!(!result.contains(original), "{result}");
        }
        assert_eq!(
            TextRedaction::new("Jane", "Jane Doe").err(),
            Some(RedactionRefused::ReplacementContainsOriginal)
        );
        assert_eq!(
            TextRedaction::new(" \n", "x").err(),
            Some(RedactionRefused::Nothing)
        );
    }

    #[test]
    fn a_text_that_was_being_typed_has_part_of_the_original() {
        let is_part = |original: &str, text: &str| {
            let Ok(redaction) = TextRedaction::new(original, "") else {
                panic!("refused");
            };
            redaction.is_partly_in(text)
        };
        for text in ["For Jane", "ne\nDoe is here", "Jane Doe"] {
            assert!(is_part("Jane Doe", text), "{text}");
        }
        assert!(!is_part("Jane Doe", "Jan is here") && !is_part("Jane Doe", ""));
        assert!(!is_part("OK", "O") && !is_part("abcd", "ab") && is_part("abcd", "abc"));
    }

    #[test]
    fn a_text_is_covered_only_as_a_whole() {
        let Ok(redaction) = TextRedaction::new("Jane Doe", "") else {
            panic!("refused");
        };
        assert!(redaction.covers(" Jane Doe"));
        assert!(!redaction.covers("Jane Doe's file") && !redaction.covers("Jane"));
    }
}
