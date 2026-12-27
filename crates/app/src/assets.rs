//! Brand logos and fonts, embedded so the app never depends on installed files.

use std::borrow::Cow;

use gpui::{App, AssetSource, Result, SharedString};

macro_rules! brand {
    ($path:literal) => {
        include_bytes!(concat!("../../../brand/", $path)).as_slice()
    };
}

/// Lockup for light backgrounds.
pub const LOCKUP_LIGHT: &str = "logos/lockup-light.svg";
/// Lockup for dark backgrounds.
pub const LOCKUP_DARK: &str = "logos/lockup-dark.svg";

const LOGOS: [(&str, &[u8]); 2] = [
    (LOCKUP_LIGHT, brand!("logos/lockup-light.svg")),
    (LOCKUP_DARK, brand!("logos/lockup-dark.svg")),
];

const FONTS: [&[u8]; 5] = [
    brand!("typography/SpaceGrotesk_400Regular.ttf"),
    brand!("typography/SpaceGrotesk_700Bold.ttf"),
    brand!("typography/Inter_400Regular.ttf"),
    brand!("typography/Inter_700Bold.ttf"),
    brand!("typography/DMMono_400Regular.ttf"),
];

pub struct BrandAssets;

impl AssetSource for BrandAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(LOGOS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(LOGOS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| (*name).into())
            .collect())
    }
}

/// Registers the bundled fonts. If that fails, text falls back to system fonts.
pub fn load_fonts(cx: &App) {
    let fonts = FONTS.map(Cow::Borrowed).to_vec();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("bundled fonts could not be loaded: {error:#}");
    }
}
