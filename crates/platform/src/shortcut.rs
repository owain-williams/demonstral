//! The one keyboard shortcut that works while another app is active.
//!
//! macOS is asked for this combination only, and reports nothing but that it was pressed. No
//! other key reaches Demonstral, so this needs no permission.

use std::{ffi::c_void, marker::PhantomData, ptr};

use objc2::MainThreadMarker;

/// Control-Option-Command-P, as Carbon counts modifiers. The key is the one in the place of P
/// on a US keyboard, whatever the current layout calls it.
const KEY: u32 = 0x23;
const MODIFIERS: u32 = CONTROL | OPTION | COMMAND;
const COMMAND: u32 = 1 << 8;
const OPTION: u32 = 1 << 11;
const CONTROL: u32 = 1 << 12;

/// Fail if another app has the same shortcut, instead of both reacting to it.
const EXCLUSIVE: u32 = 1;

/// The only kind of event that is asked for.
const HOT_KEY_PRESSED: EventType = EventType {
    class: u32::from_be_bytes(*b"keyb"),
    kind: 5,
};

#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}

#[repr(C)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

type Callback = extern "C" fn(call: *mut c_void, event: *mut c_void, data: *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    safe fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        callback: Callback,
        count: usize,
        types: *const EventType,
        data: *mut c_void,
        handler: *mut *mut c_void,
    ) -> i32;
    fn RemoveEventHandler(handler: *mut c_void) -> i32;
    fn RegisterEventHotKey(
        key: u32,
        modifiers: u32,
        id: HotKeyId,
        target: *mut c_void,
        options: u32,
        hot_key: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(hot_key: *mut c_void) -> i32;
}

type OnPress = Box<dyn Fn()>;

/// Works until it is dropped. There can be only one at a time.
pub struct Shortcut {
    /// Null until each is made.
    handler: *mut c_void,
    hot_key: *mut c_void,
    /// Owned. The handler has it too.
    on_press: *mut OnPress,
    /// Carbon events belong to the main thread.
    _not_send: PhantomData<*mut ()>,
}

impl Shortcut {
    /// Calls `on_press` on the main thread for every press. It must not drop the shortcut.
    /// `None` if macOS refuses, such as when another app has the same shortcut, or when not
    /// called on the main thread.
    pub fn register(on_press: impl Fn() + 'static) -> Option<Self> {
        MainThreadMarker::new()?;
        let target = GetApplicationEventTarget();
        // From here on, dropping it cleans up whatever was made.
        let mut shortcut = Self {
            handler: ptr::null_mut(),
            hot_key: ptr::null_mut(),
            on_press: Box::into_raw(Box::new(Box::new(on_press))),
            _not_send: PhantomData,
        };
        // SAFETY: the list has one entry and is only read during the call. `on_press` is freed
        // only after the handler has been removed.
        let status = unsafe {
            InstallEventHandler(
                target,
                pressed,
                1,
                &HOT_KEY_PRESSED,
                shortcut.on_press.cast(),
                &mut shortcut.handler,
            )
        };
        if status != 0 {
            return None;
        }
        let id = HotKeyId {
            signature: u32::from_be_bytes(*b"Dmst"),
            id: 1,
        };
        // SAFETY: plain values, and a place for the result that outlives the call.
        let status = unsafe {
            RegisterEventHotKey(KEY, MODIFIERS, id, target, EXCLUSIVE, &mut shortcut.hot_key)
        };
        (status == 0).then_some(shortcut)
    }
}

impl Drop for Shortcut {
    fn drop(&mut self) {
        // SAFETY: each was made by `register` if it is not null, and is released once. This is
        // the main thread, so the handler is not running.
        unsafe {
            if !self.hot_key.is_null() {
                UnregisterEventHotKey(self.hot_key);
            }
            if !self.handler.is_null() {
                RemoveEventHandler(self.handler);
            }
            drop(Box::from_raw(self.on_press));
        }
    }
}

extern "C" fn pressed(_: *mut c_void, _: *mut c_void, data: *mut c_void) -> i32 {
    // SAFETY: `register` passed this pointer, and it is valid for as long as the handler is
    // installed.
    let on_press = unsafe { &*data.cast::<OnPress>() };
    on_press();
    0
}
