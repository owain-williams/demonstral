//! Typed access to the brand tokens in `brand/design/tokens.json`.

use std::sync::LazyLock;

use gpui::{Pixels, Rgba, SharedString, WindowAppearance, px};
use serde::Deserialize;

static TOKENS: LazyLock<Tokens> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../brand/design/tokens.json"))
        .expect("the embedded brand tokens are valid; covered by a test")
});

pub fn tokens() -> &'static Tokens {
    &TOKENS
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    color: Colors,
    pub font: Fonts,
    pub type_size: TypeSizes,
}

impl Tokens {
    pub fn palette(&self, appearance: WindowAppearance) -> &Palette {
        if is_dark(appearance) {
            &self.color.dark
        } else {
            &self.color.light
        }
    }
}

pub fn is_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

#[derive(Deserialize)]
struct Colors {
    light: Palette,
    dark: Palette,
}

#[derive(Deserialize)]
pub struct Palette {
    pub background: Rgba,
    pub foreground: Rgba,
    pub muted: Rgba,
    pub border: Rgba,
}

#[derive(Deserialize)]
pub struct Fonts {
    pub display: Font,
    pub body: Font,
    pub mono: Font,
}

#[derive(Deserialize)]
pub struct Font {
    pub family: SharedString,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeSizes {
    caption: f32,
    body: f32,
    body_large: f32,
    subhead: f32,
    heading: f32,
}

impl TypeSizes {
    pub fn caption(&self) -> Pixels {
        px(self.caption)
    }
    pub fn body(&self) -> Pixels {
        px(self.body)
    }
    pub fn body_large(&self) -> Pixels {
        px(self.body_large)
    }
    pub fn subhead(&self) -> Pixels {
        px(self.subhead)
    }
    pub fn heading(&self) -> Pixels {
        px(self.heading)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: Rgba) -> f32 {
        let linear = |channel: f32| {
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn appearance_selects_the_matching_palette() {
        let light = tokens().palette(WindowAppearance::Light).background;
        let dark = tokens().palette(WindowAppearance::Dark).background;
        assert_eq!(light, gpui::rgb(0xF5F1E8));
        assert_eq!(dark, gpui::rgb(0x161716));
    }

    #[test]
    fn text_is_readable_in_both_appearances() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let palette = tokens().palette(appearance);
            for text in [palette.foreground, palette.muted] {
                assert!(contrast(text, palette.background) >= 4.5, "{appearance:?}");
            }
        }
    }
}
