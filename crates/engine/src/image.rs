//! Screenshots: their pixels while in memory, and what is recorded about each one.

use std::fmt;

use demonstral_model::AssetId;
use serde::{Deserialize, Serialize};

use crate::{Bounds, Point};

/// A screenshot that belongs to an interaction, or why there is none.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Image {
    Captured(Screenshot),
    /// The window was still changing, or was used again, so this may not be the final result.
    /// Never used for an image from before an interaction.
    DidNotSettle(Screenshot),
    Unavailable(NoImage),
}

impl Image {
    pub fn screenshot(&self) -> Option<&Screenshot> {
        match self {
            Self::Captured(screenshot) | Self::DidNotSettle(screenshot) => Some(screenshot),
            Self::Unavailable(_) => None,
        }
    }
}

/// Why there is no image. Never says what was on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoImage {
    /// The version of Demonstral that recorded this could not take screenshots.
    NotSupported,
    /// This version of macOS cannot leave other windows out of a screenshot.
    SystemTooOld,
    /// macOS did not provide a usable screenshot.
    Failed,
    /// Too many images were still waiting to be saved.
    Busy,
    /// None was taken at a moment that counts.
    NotInTime,
    /// The next interaction began first.
    NextInteraction,
    /// Recording was paused or suspended first.
    Paused,
    /// Recording stopped first.
    Stopped,
}

/// One use of a saved image. Identical images share a file, so when and where it was taken is
/// kept here.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Screenshot {
    pub asset: AssetId,
    pub scope: Scope,
    /// macOS took it between these two times since the session started.
    pub taken_from_ms: u64,
    pub taken_until_ms: u64,
    /// In pixels.
    pub width: u32,
    pub height: u32,
    pub mapping: Mapping,
}

/// Part of an image, in pixels from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelArea {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Screenshot {
    /// Where something in the window is in the image. Leaves out what falls outside the image,
    /// and is `None` if nothing is left.
    pub fn area_of(&self, bounds: Bounds) -> Option<PixelArea> {
        let (left, top) = self.pixel(bounds.x, bounds.y);
        let (right, bottom) = self.pixel(bounds.x + bounds.width, bounds.y + bounds.height);
        let (x, y) = (left.max(0.0), top.max(0.0));
        let width = right.min(self.width.into()) - x;
        let height = bottom.min(self.height.into()) - y;
        (width > 0.0 && height > 0.0).then_some(PixelArea {
            x,
            y,
            width,
            height,
        })
    }

    /// Where a point in the window is in the image, as x and y. `None` if it is outside.
    pub fn pixel_of(&self, at: Point) -> Option<(f64, f64)> {
        let (x, y) = self.pixel(at.x, at.y);
        let is_inside =
            (0.0..=self.width.into()).contains(&x) && (0.0..=self.height.into()).contains(&y);
        is_inside.then_some((x, y))
    }

    /// The image starts at the top left of the window, which is what targets are relative to.
    fn pixel(&self, x: f64, y: f64) -> (f64, f64) {
        let origin = self.mapping.origin;
        self.mapping.to_pixel(ScreenPoint {
            x: origin.x + x,
            y: origin.y + y,
        })
    }
}

/// What a screenshot shows, and all it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    /// A single window. The number means nothing once the window has closed.
    Window(u32),
}

/// A place on screen in points, from the top left of the main display. Negative on displays
/// left of or above it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScreenPoint {
    pub x: f64,
    pub y: f64,
}

/// How the pixels of an image relate to the screen.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mapping {
    /// Where the top left corner of the image was.
    pub origin: ScreenPoint,
    /// Pixels per point.
    pub scale: f64,
}

impl Mapping {
    pub fn to_screen(self, x: f64, y: f64) -> ScreenPoint {
        ScreenPoint {
            x: self.origin.x + x / self.scale,
            y: self.origin.y + y / self.scale,
        }
    }

    /// The pixel at a place on screen, as x and y. Outside the image if the place is.
    pub fn to_pixel(self, at: ScreenPoint) -> (f64, f64) {
        (
            (at.x - self.origin.x) * self.scale,
            (at.y - self.origin.y) * self.scale,
        )
    }
}

/// An image in memory.
#[derive(Clone, PartialEq)]
pub struct Shot {
    pub scope: Scope,
    pub width: u32,
    pub height: u32,
    pub mapping: Mapping,
    /// RGBA, 8 bits each, in sRGB, row by row without padding. Alpha is not premultiplied.
    pub pixels: Vec<u8>,
}

/// Leaves out the pixels, so that they cannot end up in a log.
impl fmt::Debug for Shot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Shot({} x {})", self.width, self.height)
    }
}

/// A shot, and when it was taken.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub shot: Shot,
    pub taken_from_ms: u64,
    pub taken_until_ms: u64,
}

impl Frame {
    /// What to record once the pixels are saved as `asset`.
    pub fn screenshot(&self, asset: AssetId) -> Screenshot {
        Screenshot {
            asset,
            scope: self.shot.scope,
            taken_from_ms: self.taken_from_ms,
            taken_until_ms: self.taken_until_ms,
            width: self.shot.width,
            height: self.shot.height,
            mapping: self.shot.mapping,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_map_to_the_screen_on_every_kind_of_display() {
        // At 1x and 2x: the main display, one to the left of it, and one above it.
        for scale in [1.0, 2.0] {
            for (x, y) in [(0.0, 0.0), (-1920.0, 130.0), (200.0, -1080.5)] {
                let origin = ScreenPoint { x, y };
                let mapping = Mapping { origin, scale };
                assert_eq!(mapping.to_screen(0.0, 0.0), origin);
                let at = mapping.to_screen(80.0, 40.0);
                let expected = ScreenPoint {
                    x: x + 80.0 / scale,
                    y: y + 40.0 / scale,
                };
                assert_eq!(at, expected);
                assert_eq!(mapping.to_pixel(at), (80.0, 40.0));
            }
        }
        let retina_on_the_left = Mapping {
            origin: ScreenPoint {
                x: -1440.0,
                y: 25.0,
            },
            scale: 2.0,
        };
        let button = ScreenPoint {
            x: -1400.0,
            y: 35.0,
        };
        assert_eq!(retina_on_the_left.to_pixel(button), (80.0, 20.0));
    }

    #[test]
    fn a_target_is_found_in_the_image_on_every_kind_of_display() {
        for scale in [1.0, 2.0] {
            for (x, y) in [(0.0, 0.0), (-1920.0, 130.0), (200.0, -1080.5)] {
                let screenshot = Screenshot {
                    asset: AssetId(1),
                    scope: Scope::Window(1),
                    taken_from_ms: 0,
                    taken_until_ms: 0,
                    width: (400.0 * scale) as u32,
                    height: (300.0 * scale) as u32,
                    mapping: Mapping {
                        origin: ScreenPoint { x, y },
                        scale,
                    },
                };
                let area = |x, y, width, height| {
                    screenshot.area_of(Bounds {
                        x,
                        y,
                        width,
                        height,
                    })
                };
                let pixels = |x, y, width, height| {
                    Some(PixelArea {
                        x: x * scale,
                        y: y * scale,
                        width: width * scale,
                        height: height * scale,
                    })
                };
                assert_eq!(area(20.0, 40.0, 80.0, 30.0), pixels(20.0, 40.0, 80.0, 30.0));
                // Scrolled partly, or entirely, out of the window.
                assert_eq!(
                    area(-10.0, 290.0, 50.0, 30.0),
                    pixels(0.0, 290.0, 40.0, 10.0)
                );
                assert_eq!(area(0.0, 300.0, 50.0, 30.0), None);
                let point = |x, y| screenshot.pixel_of(Point { x, y });
                assert_eq!(point(12.5, 40.0), Some((12.5 * scale, 40.0 * scale)));
                assert_eq!(point(401.0, 40.0), None);
            }
        }
    }

    #[test]
    fn everything_about_an_image_is_stored() {
        let screenshot = Screenshot {
            asset: AssetId(4),
            scope: Scope::Window(17),
            taken_from_ms: 900,
            taken_until_ms: 1000,
            width: 800,
            height: 600,
            mapping: Mapping {
                origin: ScreenPoint { x: -400.0, y: 25.0 },
                scale: 2.0,
            },
        };
        let image = Image::DidNotSettle(screenshot);
        let json = serde_json::to_value(image).unwrap();
        let expected = serde_json::json!({"didNotSettle": {
            "asset": "asset-004",
            "scope": {"window": 17},
            "takenFromMs": 900,
            "takenUntilMs": 1000,
            "width": 800,
            "height": 600,
            "mapping": {"origin": {"x": -400.0, "y": 25.0}, "scale": 2.0},
        }});
        assert_eq!(json, expected);
        assert_eq!(serde_json::from_value::<Image>(json).unwrap(), image);
    }

    #[test]
    fn pixels_are_never_printed() {
        let shot = Shot {
            scope: Scope::Window(1),
            width: 1,
            height: 1,
            mapping: Mapping {
                origin: ScreenPoint { x: 0.0, y: 0.0 },
                scale: 1.0,
            },
            pixels: vec![201, 202, 203, 204],
        };
        assert_eq!(format!("{shot:?}"), "Shot(1 x 1)");
    }
}
