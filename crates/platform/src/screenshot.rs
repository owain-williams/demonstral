//! Screenshots of a single window, with the menus, sheets and dialogs that are tied to it.
//! macOS is asked for each of them alone, never for an area of the screen, so no image can
//! contain anything else. Needs the Screen Recording permission.
//!
//! This is the only code in the app that reads pixels.

use std::{
    sync::mpsc::{SyncSender, sync_channel},
    time::{Duration, Instant},
};

use block2::RcBlock;
use demonstral_engine::{Mapping, Scope, ScreenPoint, Shot};
use objc2::{
    AnyThread,
    rc::{Retained, autoreleasepool},
    runtime::NSObjectProtocol,
    sel,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo, kCGColorSpaceSRGB,
};
use objc2_foundation::NSError;
use objc2_screen_capture_kit::{
    SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration,
    SCStreamErrorCode, SCStreamErrorDomain,
};

use crate::{Guard, Selection, Window};

/// Longest wait for macOS.
const TIMEOUT: Duration = Duration::from_secs(1);

/// Why there is no screenshot. Never says what was on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoShot {
    /// macOS refused for lack of Screen Recording, whatever the permission check says.
    Refused,
    /// This macOS adds child windows to an image by itself, before anything has checked them.
    SystemTooOld,
    Failed(String),
}

impl NoShot {
    fn failed(reason: &str) -> Self {
        Self::Failed(reason.into())
    }
}

type Taken = Result<Shot, NoShot>;

/// Takes screenshots of one selected window at a time and what is tied to it, without any other
/// window, the pointer or a shadow. Create it only once the user has started recording.
pub struct Camera {
    selection: Selection,
    guard: Guard,
}

impl Camera {
    pub fn new(selection: Selection) -> Self {
        Self {
            guard: Guard::new(selection.clone()),
            selection,
        }
    }

    /// Takes one of this window now, if it is selected. Waits for macOS, so call it away from
    /// the UI thread.
    pub fn take(&mut self, id: u32) -> Taken {
        let windows = self.selection.windows();
        if windows.iter().all(|selected| selected.id != id) {
            return Err(NoShot::failed("the window is not selected"));
        }
        autoreleasepool(|_| {
            // Before asking for anything.
            configuration(1, 1)?;
            let windows = self.in_view(id)?;
            let mut shots = capture(&windows)?.into_iter();
            // Otherwise it is not certain where on screen the image was, or that everything in
            // it was tied to the window.
            let places = |windows: &[Window]| -> Vec<_> {
                windows
                    .iter()
                    .map(|window| (window.id, window.frame))
                    .collect()
            };
            if places(&self.in_view(id)?) != places(&windows) {
                return Err(NoShot::failed("the window changed meanwhile"));
            }
            let window = shots.next().ok_or_else(|| NoShot::failed("no image"))?;
            window
                .with_in_front(shots.as_slice())
                .ok_or_else(|| NoShot::failed("the images do not fit together"))
        })
    }

    /// The window and what is tied to it, back to front.
    fn in_view(&mut self, id: u32) -> Result<Vec<Window>, NoShot> {
        self.guard
            .in_view(id)
            .ok_or_else(|| NoShot::failed("the window is not on screen, or not certainly alone"))
    }
}

/// Takes one image of each window, in the same order. The scope of each is the first.
fn capture(windows: &[Window]) -> Result<Vec<Shot>, NoShot> {
    let scope = Scope::Window(windows.first().map_or(0, |window| window.id));
    let deadline = Instant::now() + TIMEOUT;
    let count = windows.len();
    // Room for every image and every failure, so that macOS never waits.
    let (finish, taken) = sync_channel(count * 2 + 1);
    let asked = windows.to_vec();
    let listed = move |content: *mut SCShareableContent, error: *mut NSError| {
        for (index, window) in asked.iter().enumerate() {
            // SAFETY: macOS passes valid objects or null.
            let started = unsafe {
                match content.as_ref() {
                    Some(content) => start(content, window, scope, index, finish.clone()),
                    None => Err(error.as_ref().into()),
                }
            };
            if let Err(problem) = started {
                let _ = finish.try_send((index, Err(problem)));
            }
        }
    };
    // SAFETY: the block matches the expected signature.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true,
            true,
            &RcBlock::new(listed),
        );
    }
    let mut shots: Vec<Option<Shot>> = vec![None; count];
    for _ in 0..count {
        // One that comes later is dropped.
        let left = deadline.saturating_duration_since(Instant::now());
        let (index, shot) = taken
            .recv_timeout(left)
            .map_err(|_| NoShot::failed("no reply in time"))?;
        shots[index] = Some(shot?);
    }
    shots
        .into_iter()
        .collect::<Option<_>>()
        .ok_or_else(|| NoShot::failed("an image is missing"))
}

/// Asks for the image of one of the windows listed. The answer comes with `index`.
fn start(
    content: &SCShareableContent,
    wanted: &Window,
    scope: Scope,
    index: usize,
    finish: SyncSender<(usize, Taken)>,
) -> Result<(), NoShot> {
    let frame = wanted.frame;
    // SAFETY: plain property access.
    let window = unsafe { content.windows() }
        .iter()
        .find(|window| unsafe {
            window.windowID() == wanted.id
                && window
                    .owningApplication()
                    .is_some_and(|app| app.processID() == wanted.pid)
        })
        .ok_or_else(|| NoShot::failed("the window is no longer available"))?;
    // SAFETY: this filter shows a single window, wherever it is and whatever covers it.
    let (filter, size, scale) = unsafe {
        let filter =
            SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window);
        let (size, scale) = (filter.contentRect().size, filter.pointPixelScale());
        (filter, size, f64::from(scale))
    };
    if size != frame.size || scale <= 0.0 {
        return Err(NoShot::failed("the size of the window is not certain"));
    }
    let width = (size.width * scale).round() as usize;
    let height = (size.height * scale).round() as usize;
    let mapping = Mapping {
        origin: ScreenPoint {
            x: frame.origin.x,
            y: frame.origin.y,
        },
        scale,
    };
    let done = move |image: *mut CGImage, error: *mut NSError| {
        // SAFETY: macOS passes valid objects or null.
        let taken = match unsafe { image.as_ref() } {
            Some(image)
                if (CGImage::width(Some(image)), CGImage::height(Some(image)))
                    == (width, height) =>
            {
                shot(image, scope, mapping)
            }
            Some(_) => Err(NoShot::failed("the image has the wrong size")),
            None => Err(unsafe { error.as_ref() }.into()),
        };
        let _ = finish.try_send((index, taken));
    };
    // SAFETY: the block matches the expected signature.
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            &filter,
            &*configuration(width, height)?,
            Some(&RcBlock::new(done)),
        );
    }
    Ok(())
}

/// An image of one window itself and nothing else.
fn configuration(width: usize, height: usize) -> Result<Retained<SCStreamConfiguration>, NoShot> {
    // SAFETY: plain property access.
    unsafe {
        let configuration = SCStreamConfiguration::new();
        // Added in macOS 14.2. By default child windows are included, before anything has
        // checked that they are in scope.
        if !configuration.respondsToSelector(sel!(setIncludeChildWindows:)) {
            return Err(NoShot::SystemTooOld);
        }
        configuration.setIncludeChildWindows(false);
        configuration.setWidth(width);
        configuration.setHeight(height);
        configuration.setShowsCursor(false);
        configuration.setIgnoreShadowsSingleWindow(true);
        Ok(configuration)
    }
}

/// Copies the pixels out of an image from macOS, whatever its format.
fn shot(image: &CGImage, scope: Scope, mapping: Mapping) -> Taken {
    let failed = || NoShot::failed("the image could not be read");
    let (width, height) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
    let mut pixels = vec![0_u8; width * height * 4];
    // SAFETY: a constant string.
    let srgb = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
    // SAFETY: the buffer has `height` rows of `width` pixels of 4 bytes, and outlives the
    // context.
    let context = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            width,
            height,
            8,
            width * 4,
            srgb.as_deref(),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }
    .ok_or_else(failed)?;
    let area = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: width as f64,
            height: height as f64,
        },
    };
    CGContext::draw_image(Some(&context), area, Some(image));
    drop(context);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        // Only the rounded corners of a window are see-through.
        if alpha != 0 && alpha != 255 {
            for colour in &mut pixel[..3] {
                *colour = ((u32::from(*colour) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    Ok(Shot {
        scope,
        width: width.try_into().map_err(|_| failed())?,
        height: height.try_into().map_err(|_| failed())?,
        window: mapping.origin,
        mapping,
        pixels,
    })
}

impl From<Option<&NSError>> for NoShot {
    fn from(error: Option<&NSError>) -> Self {
        let Some(error) = error else {
            return Self::failed("failed without an error");
        };
        // SAFETY: a constant string.
        let is_stream_error = *error.domain() == *unsafe { SCStreamErrorDomain };
        if is_stream_error && error.code() == SCStreamErrorCode::UserDeclined.0 {
            return Self::Refused;
        }
        Self::Failed(format!("{} {}", error.domain(), error.code()))
    }
}

#[cfg(test)]
mod tests {
    use objc2_core_graphics::CGBitmapContextCreateImage;
    use objc2_foundation::ns_string;

    use super::*;
    use crate::Selected;

    #[test]
    fn recognises_only_a_refused_permission() {
        let domain = unsafe { SCStreamErrorDomain };
        let failure = |code, domain| NoShot::from(Some(&*NSError::new(code, domain)));
        assert_eq!(failure(-3801, domain), NoShot::Refused);
        assert!(matches!(failure(-3802, domain), NoShot::Failed(_)));
        assert!(matches!(
            failure(-3801, ns_string!("another domain")),
            NoShot::Failed(_)
        ));
        assert!(matches!(NoShot::from(None), NoShot::Failed(_)));
    }

    #[test]
    fn only_the_window_itself_is_asked_for() {
        // On a macOS that cannot do this, there is no screenshot at all.
        if let Ok(configuration) = configuration(80, 60) {
            unsafe {
                assert!(!configuration.includeChildWindows());
                assert!(!configuration.showsCursor());
                assert!(configuration.ignoreShadowsSingleWindow());
                assert_eq!((configuration.width(), configuration.height()), (80, 60));
            }
        }
    }

    #[test]
    fn pixels_are_copied_top_row_first() {
        let srgb = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
        // SAFETY: with a null pointer, the context makes its own buffer.
        let context = unsafe {
            CGBitmapContextCreate(
                std::ptr::null_mut(),
                2,
                2,
                8,
                0,
                srgb.as_deref(),
                CGImageAlphaInfo::PremultipliedLast.0,
            )
        };
        // Red and see-through white above, green and nothing below. The origin is at the
        // bottom.
        for (x, y, [red, green, blue, alpha]) in [
            (0.0, 1.0, [1.0, 0.0, 0.0, 1.0]),
            (1.0, 1.0, [1.0, 1.0, 1.0, 0.5]),
            (0.0, 0.0, [0.0, 1.0, 0.0, 1.0]),
        ] {
            CGContext::set_rgb_fill_color(context.as_deref(), red, green, blue, alpha);
            let pixel = CGRect {
                origin: CGPoint { x, y },
                size: CGSize {
                    width: 1.0,
                    height: 1.0,
                },
            };
            CGContext::fill_rect(context.as_deref(), pixel);
        }
        let image = CGBitmapContextCreateImage(context.as_deref()).unwrap();
        let mapping = Mapping {
            origin: ScreenPoint { x: -10.0, y: 5.0 },
            scale: 2.0,
        };
        let shot = shot(&image, Scope::Window(3), mapping).unwrap();
        assert_eq!((shot.width, shot.height), (2, 2));
        assert_eq!((shot.scope, shot.mapping), (Scope::Window(3), mapping));
        let expected = [
            [255, 0, 0, 255],
            [255, 255, 255, 128],
            [0, 255, 0, 255],
            [0, 0, 0, 0],
        ];
        // macOS may convert colours on the way, and rounds.
        for (found, expected) in shot.pixels.iter().zip(expected.concat()) {
            assert!(found.abs_diff(expected) <= 2, "{:?}", shot.pixels);
        }
    }

    #[test]
    fn a_window_that_does_not_exist_gives_no_screenshot() {
        let own = Selected {
            id: 1,
            pid: std::process::id() as i32,
            app: "Test".into(),
        };
        let mut camera = Camera::new(Selection::new([own]));
        assert!(camera.take(1).is_err());
        let refused = Err(NoShot::failed("the window is not selected"));
        assert_eq!(camera.take(2), refused);
    }
}
