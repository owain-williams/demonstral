//! Accessibility notifications. The lookups are the app's own.

use std::{ffi::c_void, ptr, ptr::NonNull, sync::mpsc::Sender};

pub use demonstral_platform::accessibility::{Attribute, Element};
pub use demonstral_policy::SecureFocus as Secure;
use objc2_application_services::{AXError, AXObserver, AXUIElement};
use objc2_core_foundation::{CFRetained, CFRunLoop, CFString, kCFRunLoopDefaultMode};

pub const NOTIFICATIONS: [&str; 5] = [
    "AXFocusedUIElementChanged",
    "AXFocusedWindowChanged",
    "AXWindowCreated",
    "AXSheetCreated",
    "AXMenuOpened",
];

/// Subscribes on the current run loop; names of received notifications go to `sender`.
/// Returns the observer, which must be kept, and the notifications that were refused.
pub fn observe(
    pid: i32,
    application: &Element,
    sender: Sender<String>,
) -> Result<(CFRetained<AXObserver>, Vec<&'static str>), AXError> {
    unsafe extern "C-unwind" fn received(
        _: NonNull<AXObserver>,
        _: NonNull<AXUIElement>,
        name: NonNull<CFString>,
        sender: *mut c_void,
    ) {
        // SAFETY: `sender` is the leaked pointer registered below.
        let sender = unsafe { &*sender.cast::<Sender<String>>() };
        let _ = sender.send(unsafe { name.as_ref() }.to_string());
    }

    let mut observer: *mut AXObserver = ptr::null_mut();
    // SAFETY: on success the call stores an observer that we own.
    let status = unsafe { AXObserver::create(pid, Some(received), NonNull::from(&mut observer)) };
    if status != AXError::Success {
        return Err(status);
    }
    let observer = NonNull::new(observer).ok_or(AXError::Failure)?;
    let observer = unsafe { CFRetained::from_raw(observer) };

    // Leaked, because the observer lives until the probe exits.
    let sender: *mut Sender<String> = Box::into_raw(Box::new(sender));
    let refused = NOTIFICATIONS
        .into_iter()
        .filter(|name| {
            let name = CFString::from_static_str(name);
            let status =
                unsafe { observer.add_notification(application.raw(), &name, sender.cast()) };
            status != AXError::Success
        })
        .collect();
    let source = unsafe { observer.run_loop_source() };
    let run_loop = CFRunLoop::current().ok_or(AXError::Failure)?;
    run_loop.add_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
    Ok((observer, refused))
}
