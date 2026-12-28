//! Brand logos and fonts compiled into the binary.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString, WindowAppearance};

use crate::theme;

const LOCKUP_LIGHT: &str = "logos/lockup-light.svg";
const LOCKUP_DARK: &str = "logos/lockup-dark.svg";

pub struct BrandAssets;

impl AssetSource for BrandAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes: &'static [u8] = match path {
            LOCKUP_LIGHT => include_bytes!("../../../brand/logos/lockup-light.svg"),
            LOCKUP_DARK => include_bytes!("../../../brand/logos/lockup-dark.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok([LOCKUP_LIGHT, LOCKUP_DARK]
            .into_iter()
            .filter(|asset| asset.starts_with(path))
            .map(SharedString::from)
            .collect())
    }
}

/// The logo drawn for the given background: "light" means for light backgrounds.
pub fn lockup(appearance: WindowAppearance) -> &'static str {
    if theme::is_dark(appearance) {
        LOCKUP_DARK
    } else {
        LOCKUP_LIGHT
    }
}

/// Every bundled font. Their OFL notices are copied into the app by `scripts/bundle`.
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    macro_rules! font {
        ($file:literal) => {
            Cow::Borrowed(include_bytes!(concat!("../../../brand/typography/", $file)).as_slice())
        };
    }
    vec![
        font!("SpaceGrotesk_400Regular.ttf"),
        font!("SpaceGrotesk_700Bold.ttf"),
        font!("Inter_400Regular.ttf"),
        font!("Inter_700Bold.ttf"),
        font!("DMMono_400Regular.ttf"),
    ]
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use gpui::{PlatformTextSystem, font};
    use gpui_platform_apple::AppleTextSystem;

    use super::*;
    use crate::theme::TOKENS;

    /// GPUI silently falls back when a family is missing, so a wrong name would
    /// otherwise go unnoticed.
    #[test]
    fn bundled_fonts_provide_every_brand_family() {
        let text_system = AppleTextSystem::new();
        text_system.add_fonts(fonts()).unwrap();
        for family in [
            &TOKENS.font.display.family,
            &TOKENS.font.body.family,
            &TOKENS.font.mono.family,
        ] {
            assert!(
                text_system.font_id(&font(family.clone())).is_ok(),
                "{family} is not available"
            );
        }
    }
}
