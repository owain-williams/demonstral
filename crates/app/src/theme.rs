//! Brand tokens, read from `brand/design/tokens.json` so the app never restates a value.

use std::{sync::LazyLock, time::Duration};

use gpui::{App, Global, Rgba, WindowAppearance, rgb};
use serde::{Deserialize, Deserializer, de::Error};

pub static TOKENS: LazyLock<Tokens> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../brand/design/tokens.json"))
        .expect("the embedded brand tokens are checked by a test")
});

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    color: Colors,
    pub font: Fonts,
    pub type_size: TypeSizes,
    pub radius: Radii,
    motion: Motion,
}

#[derive(Deserialize)]
struct Colors {
    light: Palette,
    dark: Palette,
    status: StatusColors,
}

/// The same in light and dark. Used as a fill behind Paper text, never alone.
#[derive(Deserialize)]
pub struct StatusColors {
    #[serde(deserialize_with = "hex_color")]
    pub reviewed: Rgba,
    #[serde(deserialize_with = "hex_color")]
    pub warning: Rgba,
    #[serde(deserialize_with = "hex_color")]
    pub draft: Rgba,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Palette {
    #[serde(deserialize_with = "hex_color")]
    pub background: Rgba,
    #[serde(deserialize_with = "hex_color")]
    pub surface: Rgba,
    #[serde(deserialize_with = "hex_color")]
    pub foreground: Rgba,
    #[serde(deserialize_with = "hex_color")]
    pub muted: Rgba,
    #[serde(deserialize_with = "hex_color")]
    pub border: Rgba,
    #[serde(deserialize_with = "hex_color")]
    pub primary: Rgba,
    #[serde(deserialize_with = "hex_color")]
    pub primary_foreground: Rgba,
    /// Links, selection and keyboard focus.
    #[serde(deserialize_with = "hex_color")]
    pub link: Rgba,
    #[serde(deserialize_with = "hex_color")]
    pub selected_background: Rgba,
}

#[derive(Deserialize)]
pub struct Fonts {
    pub display: Font,
    pub body: Font,
    pub mono: Font,
}

#[derive(Deserialize)]
pub struct Font {
    pub family: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeSizes {
    pub caption: f32,
    pub body: f32,
    pub body_large: f32,
    pub subhead: f32,
    pub heading: f32,
}

#[derive(Deserialize)]
pub struct Radii {
    pub control: f32,
    pub panel: f32,
}

/// How long animations take, in milliseconds.
#[derive(Deserialize)]
struct Motion {
    normal: u64,
}

/// How long a panel takes to open or close.
pub fn panel_motion() -> Duration {
    Duration::from_millis(TOKENS.motion.normal)
}

/// The appearance every screen draws with, kept up to date by `Workspace`.
#[derive(Clone, Copy)]
pub struct CurrentAppearance(pub WindowAppearance);

impl Global for CurrentAppearance {}

/// The palette for the current appearance.
pub fn colors(cx: &App) -> &'static Palette {
    palette(cx.global::<CurrentAppearance>().0)
}

pub fn status_colors() -> &'static StatusColors {
    &TOKENS.color.status
}

/// Text on a status colour, in light and dark.
pub fn on_status() -> Rgba {
    TOKENS.color.light.background
}

pub fn is_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

pub fn palette(appearance: WindowAppearance) -> &'static Palette {
    if is_dark(appearance) {
        &TOKENS.color.dark
    } else {
        &TOKENS.color.light
    }
}

fn hex_color<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Rgba, D::Error> {
    let text = String::deserialize(deserializer)?;
    text.strip_prefix('#')
        .filter(|digits| digits.len() == 6)
        .and_then(|digits| u32::from_str_radix(digits, 16).ok())
        .map(rgb)
        .ok_or_else(|| D::Error::custom(format!("expected #RRGGBB, found {text:?}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_come_from_the_brand_tokens() {
        assert_eq!(
            palette(WindowAppearance::Light).background,
            rgb(0xF5F1E8),
            "light uses Paper"
        );
        assert_eq!(
            palette(WindowAppearance::VibrantDark).background,
            rgb(0x161716),
            "dark uses Ink"
        );
    }

    /// As WCAG 2 defines it.
    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let light = |color: Rgba| {
            let [r, g, b] = [color.r, color.g, color.b].map(|part| {
                if part <= 0.04045 {
                    part / 12.92
                } else {
                    ((part + 0.055) / 1.055).powf(2.4)
                }
            });
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Every pair that the app uses, in each appearance. All text counts as body text, although
    /// some of it is large. `docs/accessibility.md` records the results, and this keeps them true.
    #[test]
    fn text_states_and_focus_can_be_told_from_what_is_behind_them() {
        const TEXT: f32 = 4.5;
        const SHAPE: f32 = 3.;
        let results = include_str!("../../../docs/accessibility.md");
        let status = status_colors();
        for (appearance, colors) in [("Light", &TOKENS.color.light), ("Dark", &TOKENS.color.dark)] {
            let (background, surface) = (colors.background, colors.surface);
            let selected = colors.selected_background;
            let link_mark = if appearance == "Dark" {
                colors.primary
            } else {
                status.warning
            };
            let pairs = [
                (
                    "Text on the background",
                    colors.foreground,
                    background,
                    TEXT,
                ),
                ("Text on a surface", colors.foreground, surface, TEXT),
                ("Text on a selection", colors.foreground, selected, TEXT),
                (
                    "Quiet text on the background",
                    colors.muted,
                    background,
                    TEXT,
                ),
                ("Quiet text on a surface", colors.muted, surface, TEXT),
                ("Quiet text on a selection", colors.muted, selected, TEXT),
                ("Selected window", colors.link, background, TEXT),
                (
                    "Main button, Recording",
                    colors.primary_foreground,
                    colors.primary,
                    TEXT,
                ),
                ("Label on an image", background, colors.link, TEXT),
                ("Reviewed, Done", on_status(), status.reviewed, TEXT),
                ("Needs review, To do", on_status(), status.warning, TEXT),
                (
                    "Excluded, Paused, Suspended",
                    on_status(),
                    status.draft,
                    TEXT,
                ),
                (
                    "Focus ring on the background",
                    colors.link,
                    background,
                    SHAPE,
                ),
                ("Focus ring on a surface", colors.link, surface, SHAPE),
                ("Focus ring on a selection", colors.link, selected, SHAPE),
                (
                    "Edge of a control on the background",
                    colors.muted,
                    background,
                    SHAPE,
                ),
                (
                    "Edge of a control on a surface",
                    colors.muted,
                    surface,
                    SHAPE,
                ),
                ("Warning mark on the timeline", link_mark, surface, SHAPE),
                (
                    "Warning mark on the timeline with the focus",
                    link_mark,
                    selected,
                    SHAPE,
                ),
            ];
            for (name, front, back, needed) in pairs {
                let ratio = contrast(front, back);
                assert!(ratio >= needed, "{appearance}, {name}: {ratio}");
                let row = format!("| {appearance} | {name} | {ratio:.2} | {needed} |");
                assert!(
                    results.contains(&row),
                    "not in docs/accessibility.md: {row}"
                );
            }
        }
    }
}
