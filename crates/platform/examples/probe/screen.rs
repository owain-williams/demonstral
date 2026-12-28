//! Window list and single-window screenshots. Screenshots need the Screen Recording permission.

use std::{sync::mpsc::sync_channel, time::Duration};

use block2::RcBlock;
use objc2::{AnyThread, rc::Retained, runtime::NSObjectProtocol, sel};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFString, CFType, CGPoint, CGRect};
use objc2_core_graphics::{
    CGImage, CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo,
    CGWindowListOption, kCGNullWindowID, kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer,
    kCGWindowName, kCGWindowNumber, kCGWindowOwnerPID,
};
use objc2_foundation::NSError;
use objc2_screen_capture_kit::{
    SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration,
    SCStreamErrorCode, SCStreamErrorDomain,
};

const TIMEOUT: Duration = Duration::from_secs(5);

/// A window as the window server lists it. Nothing here is a pixel.
#[derive(Clone, Debug)]
pub struct Window {
    pub id: u32,
    pub pid: i32,
    pub layer: i32,
    pub frame: CGRect,
    pub alpha: f64,
    /// Absent without the Screen Recording permission.
    pub title: Option<String>,
}

/// Windows now on screen, front to back.
pub fn windows() -> Vec<Window> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, kCGNullWindowID) else {
        return Vec::new();
    };
    // SAFETY: the call is documented to return dictionaries with string keys.
    let list: &CFArray<CFDictionary<CFString, CFType>> = unsafe { list.cast_unchecked() };
    list.iter().filter_map(|info| window(&info)).collect()
}

fn window(info: &CFDictionary<CFString, CFType>) -> Option<Window> {
    let number = |key| info.get(key)?.downcast::<CFNumber>().ok();
    // SAFETY: these are constant strings, and `frame` outlives the call that fills it.
    unsafe {
        let bounds = info.get(kCGWindowBounds)?.downcast::<CFDictionary>().ok()?;
        let mut frame = CGRect::ZERO;
        if !CGRectMakeWithDictionaryRepresentation(Some(&bounds), &mut frame) {
            return None;
        }
        Some(Window {
            id: number(kCGWindowNumber)?.as_i64()?.try_into().ok()?,
            pid: number(kCGWindowOwnerPID)?.as_i32()?,
            layer: number(kCGWindowLayer)?.as_i32()?,
            alpha: number(kCGWindowAlpha)?.as_f64()?,
            frame,
            title: info
                .get(kCGWindowName)
                .and_then(|title| title.downcast::<CFString>().ok())
                .map(|title| title.to_string()),
        })
    }
}

pub fn contains(frame: CGRect, point: CGPoint) -> bool {
    let (x, y) = (point.x - frame.origin.x, point.y - frame.origin.y);
    x >= 0.0 && y >= 0.0 && x < frame.size.width && y < frame.size.height
}

/// The frontmost visible window at a point, of any app.
pub fn topmost(windows: &[Window], point: CGPoint) -> Option<&Window> {
    windows
        .iter()
        .find(|window| window.alpha > 0.0 && contains(window.frame, point))
}

/// What a screenshot measured. The image itself is dropped, never saved.
#[derive(Clone, Copy, Debug)]
pub struct Shot {
    pub width: usize,
    pub height: usize,
    pub scale: f32,
    pub frame: CGRect,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// macOS refused for lack of Screen Recording, whatever the permission check says.
    Refused,
    Other(String),
}

/// Captures one window by ID, without its sheets, menus and other child windows. macOS adds
/// those by default, before anything has checked that they are in scope.
pub fn capture(id: u32) -> Result<Shot, Failure> {
    let (send, receive) = sync_channel(1);
    let finish = send.clone();
    let captured = move |content: *mut SCShareableContent, error: *mut NSError| {
        // SAFETY: the system passes valid objects or null.
        let Some(content) = (unsafe { content.as_ref() }) else {
            let _ = finish.try_send(Err(unsafe { error.as_ref() }.into()));
            return;
        };
        let windows = unsafe { content.windows() };
        let Some(window) = windows.iter().find(|w| unsafe { w.windowID() } == id) else {
            let _ = finish.try_send(Err(Failure::Other(
                "the window is no longer available".into(),
            )));
            return;
        };
        let filter = unsafe {
            SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window)
        };
        capture_filter(&filter, finish.clone());
    };
    // SAFETY: the block matches the expected signature.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true,
            true,
            &RcBlock::new(captured),
        );
    }
    receive
        .recv_timeout(TIMEOUT)
        .unwrap_or_else(|_| Err(Failure::Other(format!("no reply within {TIMEOUT:?}"))))
}

fn capture_filter(
    filter: &Retained<SCContentFilter>,
    finish: std::sync::mpsc::SyncSender<Result<Shot, Failure>>,
) {
    // SAFETY: plain property access, and a block that matches the expected signature.
    unsafe {
        let (frame, scale) = (filter.contentRect(), filter.pointPixelScale());
        let configuration = SCStreamConfiguration::new();
        // Added in macOS 14.2.
        if !configuration.respondsToSelector(sel!(setIncludeChildWindows:)) {
            let _ = finish.try_send(Err(Failure::Other(
                "this macOS cannot leave out child windows".into(),
            )));
            return;
        }
        configuration.setIncludeChildWindows(false);
        configuration.setWidth((frame.size.width * f64::from(scale)).round() as usize);
        configuration.setHeight((frame.size.height * f64::from(scale)).round() as usize);
        configuration.setShowsCursor(false);
        configuration.setIgnoreShadowsSingleWindow(true);
        let done = move |image: *mut CGImage, error: *mut NSError| {
            let result = match image.as_ref() {
                Some(image) => Ok(Shot {
                    width: CGImage::width(Some(image)),
                    height: CGImage::height(Some(image)),
                    scale,
                    frame,
                }),
                None => Err(error.as_ref().into()),
            };
            let _ = finish.try_send(result);
        };
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            filter,
            &configuration,
            Some(&RcBlock::new(done)),
        );
    }
}

impl From<Option<&NSError>> for Failure {
    fn from(error: Option<&NSError>) -> Self {
        let Some(error) = error else {
            return Self::Other("failed without an error".into());
        };
        // SAFETY: a constant string.
        let is_stream_error = *error.domain() == *unsafe { SCStreamErrorDomain };
        if is_stream_error && error.code() == SCStreamErrorCode::UserDeclined.0 {
            return Self::Refused;
        }
        Self::Other(format!("{} {}", error.domain(), error.code()))
    }
}

#[cfg(test)]
mod tests {
    use objc2_foundation::ns_string;

    use super::*;

    #[test]
    fn recognises_only_a_refused_permission() {
        let domain = unsafe { SCStreamErrorDomain };
        let failure = |code, domain| Failure::from(Some(&*NSError::new(code, domain)));
        assert_eq!(failure(-3801, domain), Failure::Refused);
        assert!(matches!(failure(-3802, domain), Failure::Other(_)));
        assert!(matches!(
            failure(-3801, ns_string!("another domain")),
            Failure::Other(_)
        ));
        assert!(matches!(Failure::from(None), Failure::Other(_)));
    }
}
