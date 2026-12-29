//! The one keyboard shortcut that works while another app is active.
//!
//! Uses the hot keys of the Carbon Event Manager. macOS calls back only for the registered
//! combination, so no other key is ever seen here, and no permission is needed.

use std::{ffi::c_void, marker::PhantomData, ptr};

use objc2::MainThreadMarker;

/// `kVK_ANSI_P`: the key at the place of P on a US keyboard.
const P: u32 = 0x23;
/// `cmdKey`, `optionKey` and `controlKey`.
const CONTROL_OPTION_COMMAND: u32 = 0x0100 | 0x0800 | 0x1000;
/// `kEventHotKeyExclusive`: fails if another app has the combination, instead of leaving it to
/// chance which of them it reaches.
const EXCLUSIVE: u32 = 1;
/// `kEventClassKeyboard` and `kEventHotKeyPressed`, the only event that is handled.
const PRESSED: EventTypeSpec = EventTypeSpec {
    class: u32::from_be_bytes(*b"keyb"),
    kind: 5,
};

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

#[repr(C)]
struct EventHotKeyId {
    signature: u32,
    id: u32,
}

type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Handler,
        type_count: usize,
        types: *const EventTypeSpec,
        data: *mut c_void,
        installed: *mut *mut c_void,
    ) -> i32;
    fn RemoveEventHandler(installed: *mut c_void) -> i32;
    fn RegisterEventHotKey(
        key: u32,
        modifiers: u32,
        id: EventHotKeyId,
        target: *mut c_void,
        options: u32,
        registered: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(registered: *mut c_void) -> i32;
}

type Pressed = Box<dyn Fn()>;

/// Control-Option-Command-P, in any app, until this is dropped.
pub struct PauseShortcut {
    registered: *mut c_void,
    handler: *mut c_void,
    pressed: *mut Pressed,
    /// Carbon events belong to the main thread.
    _main_thread: PhantomData<*const ()>,
}

impl PauseShortcut {
    /// `pressed` is called on the main thread, once for each press. `None` if macOS does not
    /// allow it, usually because another app has the combination, or away from the main thread.
    pub fn register(pressed: impl Fn() + 'static) -> Option<Self> {
        MainThreadMarker::new()?;
        // From here on, dropping it cleans up whatever there is.
        let mut this = Self {
            registered: ptr::null_mut(),
            handler: ptr::null_mut(),
            pressed: Box::into_raw(Box::new(Box::new(pressed))),
            _main_thread: PhantomData,
        };
        let id = EventHotKeyId {
            signature: u32::from_be_bytes(*b"Dmst"),
            id: 1,
        };
        // SAFETY: this is the main thread. The types and results are only used during the calls,
        // and `pressed` lives until the handler has been removed.
        let is_registered = unsafe {
            let target = GetApplicationEventTarget();
            let data = this.pressed.cast();
            InstallEventHandler(target, on_press, 1, &PRESSED, data, &mut this.handler) == 0
                && RegisterEventHotKey(
                    P,
                    CONTROL_OPTION_COMMAND,
                    id,
                    target,
                    EXCLUSIVE,
                    &mut this.registered,
                ) == 0
        };
        is_registered.then_some(this)
    }
}

impl Drop for PauseShortcut {
    fn drop(&mut self) {
        // SAFETY: this is the main thread, because it cannot leave it. Each is released once, and
        // `pressed` only after the handler that uses it.
        unsafe {
            if !self.registered.is_null() {
                UnregisterEventHotKey(self.registered);
            }
            if !self.handler.is_null() {
                RemoveEventHandler(self.handler);
            }
            drop(Box::from_raw(self.pressed));
        }
    }
}

extern "C" fn on_press(_: *mut c_void, _: *mut c_void, data: *mut c_void) -> i32 {
    // SAFETY: this is what `register` passed, which outlives the handler.
    let pressed = unsafe { &*data.cast::<Pressed>() };
    pressed();
    0
}
