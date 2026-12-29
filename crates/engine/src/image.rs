//! Screenshots: their pixels while in memory, and what is recorded about each one.

use std::fmt;

use demonstral_model::{Area, AssetId};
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

    pub(crate) fn screenshot_mut(&mut self) -> Option<&mut Screenshot> {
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
    /// There is no image from before a checkpoint, only one of that moment.
    Checkpoint,
}

/// Completes "There is no image, because …".
impl fmt::Display for NoImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotSupported => "this version of Demonstral could not take screenshots",
            Self::SystemTooOld => "screenshots of a single window need macOS 14.2 or later",
            Self::Failed => "macOS did not provide a screenshot",
            Self::Busy => "too many images were still being saved",
            Self::NotInTime => "none was taken close enough to that moment",
            Self::NextInteraction => "the window was used again first",
            Self::Paused => "recording paused or was suspended first",
            Self::Stopped => "recording stopped first",
            Self::Checkpoint => "a checkpoint has only one image, of that moment",
        })
    }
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
    /// Where the top left corner of the window was. The image begins further left or higher if
    /// a menu, sheet or dialog extends beyond the window there. Absent in recordings from before
    /// those were included: the image then begins at the window.
    #[serde(default)]
    pub window: Option<ScreenPoint>,
}

impl Screenshot {
    /// The pixel at a place given relative to the window, as targets are.
    pub fn pixel_at(&self, place: Point) -> (f64, f64) {
        let window = self.window.unwrap_or(self.mapping.origin);
        self.mapping.to_pixel(ScreenPoint {
            x: window.x + place.x,
            y: window.y + place.y,
        })
    }

    /// The same for only this part of the image, which has to be inside it.
    pub fn cropped(mut self, part: Area) -> Self {
        // Older recordings have no place for the window, because the image begins there.
        self.window = Some(self.window.unwrap_or(self.mapping.origin));
        self.mapping.origin = self.mapping.to_screen(part.x.into(), part.y.into());
        (self.width, self.height) = (part.width, part.height);
        self
    }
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
    /// Where a target is in the image. Leaves out what falls outside the image, and is `None` if
    /// nothing is left.
    pub fn area_of(&self, bounds: Bounds) -> Option<PixelArea> {
        let (left, top) = self.pixel_at(Point {
            x: bounds.x,
            y: bounds.y,
        });
        let (right, bottom) = self.pixel_at(Point {
            x: bounds.x + bounds.width,
            y: bounds.y + bounds.height,
        });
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

    /// Where a clicked point is in the image, as x and y. `None` if it is outside.
    pub fn pixel_of(&self, at: Point) -> Option<(f64, f64)> {
        let (x, y) = self.pixel_at(at);
        let is_inside =
            (0.0..=self.width.into()).contains(&x) && (0.0..=self.height.into()).contains(&y);
        is_inside.then_some((x, y))
    }
}

/// What a screenshot shows, and all it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    /// A single window, with the open menus, sheets and dialogs that are tied to it. Anywhere
    /// else is blank. The number means nothing once the window has closed.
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
    /// Where the top left corner of the window was, wherever the image begins.
    pub window: ScreenPoint,
    /// RGBA, 8 bits each, in sRGB, row by row without padding. Alpha is not premultiplied.
    pub pixels: Vec<u8>,
}

impl Shot {
    /// Puts shots of a window and of what is in front of it into one image, each where it was on
    /// screen. `front` is back to front. What none of them covers stays blank. `None` if their
    /// scales differ, or if the result would be too large to be real.
    pub fn with_in_front(self, front: &[Self]) -> Option<Self> {
        if front.is_empty() {
            return Some(self);
        }
        let scale = self.mapping.scale;
        let parts = || std::iter::once(&self).chain(front);
        if parts().any(|part| part.mapping.scale != scale) {
            return None;
        }
        let origin = parts().fold(self.mapping.origin, |origin, part| ScreenPoint {
            x: origin.x.min(part.mapping.origin.x),
            y: origin.y.min(part.mapping.origin.y),
        });
        let mapping = Mapping { origin, scale };
        // In whole pixels from the corner of the image.
        let place = |part: &Self| {
            let (x, y) = mapping.to_pixel(part.mapping.origin);
            (x.round() as usize, y.round() as usize)
        };
        let (mut width, mut height) = (0, 0);
        for part in parts() {
            let (x, y) = place(part);
            width = width.max(x.checked_add(part.width as usize)?);
            height = height.max(y.checked_add(part.height as usize)?);
        }
        if width.checked_mul(height)? > MOST_PIXELS {
            return None;
        }
        let mut pixels = vec![0; width * height * 4];
        for part in parts() {
            let (x, y) = place(part);
            let rows = part.pixels.chunks_exact(part.width as usize * 4);
            for (row, source) in rows.enumerate() {
                let start = ((y + row) * width + x) * 4;
                let target = &mut pixels[start..start + source.len()];
                let source = source.as_chunks::<4>().0;
                for (below, above) in target.as_chunks_mut::<4>().0.iter_mut().zip(source) {
                    *below = over(*above, *below);
                }
            }
        }
        Some(Self {
            scope: self.scope,
            width: width.try_into().ok()?,
            height: height.try_into().ok()?,
            mapping,
            window: self.window,
            pixels,
        })
    }
}

/// More than several of the largest displays together.
const MOST_PIXELS: usize = 100_000_000;

/// One pixel seen through another. Neither is premultiplied.
fn over(above: [u8; 4], below: [u8; 4]) -> [u8; 4] {
    let (a, b) = (u32::from(above[3]), u32::from(below[3]));
    if a == 255 || b == 0 {
        return above;
    }
    if a == 0 {
        return below;
    }
    // In 255ths of 255ths.
    let (a, b) = (a * 255, b * (255 - a));
    let alpha = a + b;
    let mix = |index: usize| {
        let sum = u32::from(above[index]) * a + u32::from(below[index]) * b;
        ((sum + alpha / 2) / alpha) as u8
    };
    [mix(0), mix(1), mix(2), ((alpha + 127) / 255) as u8]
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
            window: Some(self.shot.window),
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
                    window: Some(ScreenPoint { x, y }),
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
    fn a_target_is_found_in_a_cropped_image() {
        let origin = ScreenPoint { x: -100.0, y: 20.0 };
        for window in [None, Some(origin)] {
            let screenshot = Screenshot {
                asset: AssetId(1),
                scope: Scope::Window(1),
                taken_from_ms: 0,
                taken_until_ms: 0,
                width: 400,
                height: 300,
                mapping: Mapping { origin, scale: 2.0 },
                window,
            };
            let cropped = screenshot.cropped(Area {
                x: 50,
                y: 30,
                width: 100,
                height: 80,
            });
            assert_eq!((cropped.width, cropped.height), (100, 80));
            assert_eq!(cropped.pixel_at(Point { x: 0.0, y: 0.0 }), (-50.0, -30.0));
            assert_eq!(
                cropped.pixel_of(Point { x: 30.0, y: 20.0 }),
                Some((10.0, 10.0))
            );
            assert_eq!(cropped.pixel_of(Point { x: 20.0, y: 20.0 }), None);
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
            window: Some(ScreenPoint { x: -380.0, y: 25.0 }),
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
            "window": {"x": -380.0, "y": 25.0},
        }});
        assert_eq!(json, expected);
        assert_eq!(serde_json::from_value::<Image>(json).unwrap(), image);
    }

    /// A shot of one colour at a place on screen.
    fn part((x, y): (f64, f64), (width, height): (u32, u32), colour: [u8; 4]) -> Shot {
        let origin = ScreenPoint { x, y };
        Shot {
            scope: Scope::Window(1),
            width,
            height,
            mapping: Mapping { origin, scale: 2.0 },
            window: origin,
            pixels: colour.repeat((width * height) as usize),
        }
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const BLANK: [u8; 4] = [0; 4];

    #[test]
    fn a_menu_beyond_the_window_leaves_the_rest_blank() {
        // On a display left of the main one. The menu begins one point left of the window and
        // one point below its top, and ends below it.
        let window = part((-100.0, 50.0), (4, 4), RED);
        let menu = part((-101.0, 51.0), (4, 4), BLUE);
        let shot = window.clone().with_in_front(&[menu]).unwrap();
        let (r, b, o) = (RED, BLUE, BLANK);
        let expected = [
            [o, o, r, r, r, r],
            [o, o, r, r, r, r],
            [b, b, b, b, r, r],
            [b, b, b, b, r, r],
            [b, b, b, b, o, o],
            [b, b, b, b, o, o],
        ];
        assert_eq!((shot.width, shot.height), (6, 6));
        assert_eq!(shot.pixels, expected.concat().concat());
        assert_eq!(shot.mapping.origin, ScreenPoint { x: -101.0, y: 50.0 });

        // Places relative to the window are still found, also outside it.
        let frame = Frame {
            shot,
            taken_from_ms: 0,
            taken_until_ms: 0,
        };
        let mut screenshot = frame.screenshot(AssetId(1));
        let pixel = |screenshot: &Screenshot, x, y| screenshot.pixel_at(Point { x, y });
        assert_eq!(pixel(&screenshot, 0.0, 0.0), (2.0, 0.0));
        assert_eq!(pixel(&screenshot, -1.0, 2.0), (0.0, 4.0));
        // So is a menu item left of the window and below it.
        let item = Bounds {
            x: -1.0,
            y: 2.0,
            width: 2.0,
            height: 1.0,
        };
        let expected = PixelArea {
            x: 0.0,
            y: 4.0,
            width: 4.0,
            height: 2.0,
        };
        assert_eq!(screenshot.area_of(item), Some(expected));
        assert_eq!(
            screenshot.pixel_of(Point { x: -1.0, y: 2.0 }),
            Some((0.0, 4.0))
        );
        // An older recording, where images begin at the window.
        screenshot.window = None;
        assert_eq!(pixel(&screenshot, 1.0, 2.0), (2.0, 4.0));

        // Without anything in front, nothing changes.
        assert_eq!(window.clone().with_in_front(&[]), Some(window));
    }

    #[test]
    fn what_is_in_front_is_seen_in_front() {
        let window = part((0.0, 0.0), (1, 1), RED);
        let see_through = part((0.0, 0.0), (1, 1), [0, 0, 255, 51]);
        let sheet = part((0.0, 0.0), (1, 1), BLUE);
        let seen = |front: &[Shot]| window.clone().with_in_front(front).unwrap().pixels;
        assert_eq!(seen(&[see_through.clone(), sheet.clone()]), BLUE);
        assert_eq!(seen(std::slice::from_ref(&see_through)), [204, 0, 51, 255]);
        // A rounded corner of a window stays see-through where nothing is behind it.
        assert_eq!(over([9, 9, 9, 0], BLANK)[3], 0);
        assert_eq!(over([0, 0, 255, 128], [255, 0, 0, 128]), [85, 0, 170, 192]);
    }

    #[test]
    fn parts_that_do_not_fit_together_give_no_image() {
        let window = part((0.0, 0.0), (1, 1), RED);
        let mut other_scale = part((0.0, 0.0), (1, 1), BLUE);
        other_scale.mapping.scale = 1.0;
        assert_eq!(window.clone().with_in_front(&[other_scale]), None);
        let far_away = part((1e9, 1e9), (1, 1), BLUE);
        assert_eq!(window.with_in_front(&[far_away]), None);
    }

    #[test]
    fn an_opened_menu_or_sheet_or_a_changed_message_is_another_image() {
        let window = part((0.0, 0.0), (4, 4), RED);
        let shown = |at, size, colour| window.clone().with_in_front(&[part(at, size, colour)]);
        // Within the window, beyond it, and a single pixel that is hardly different.
        for changed in [
            shown((0.0, 0.0), (2, 2), BLUE),
            shown((1.0, 1.0), (4, 4), BLUE),
            shown((0.0, 0.0), (1, 1), [254, 0, 0, 255]),
        ] {
            assert_ne!(changed.unwrap(), window);
        }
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
            window: ScreenPoint { x: 0.0, y: 0.0 },
            pixels: vec![201, 202, 203, 204],
        };
        assert_eq!(format!("{shot:?}"), "Shot(1 x 1)");
    }
}
