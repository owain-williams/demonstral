//! The keyboard shortcuts that work while another app is active.
//!
//! Uses the hot keys of the Carbon Event Manager. macOS calls back only for the registered
//! combinations, so no other key is ever seen here, and no permission is needed.

use std::{ffi::c_void, marker::PhantomData, ptr};

use objc2::MainThreadMarker;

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

/// `eventNotHandledErr`: leaves the event to the next handler.
const NOT_HANDLED: i32 = -9874;
const SIGNATURE: u32 = u32::from_be_bytes(*b"Dmst");

/// What can be done from any app, each with Control-Option-Command and one key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotKey {
    /// P, to pause and resume.
    Pause,
    /// R, to go to the recorder panel and back.
    Panel,
}

impl HotKey {
    /// `kVK_ANSI_P` and `kVK_ANSI_R`: the keys at the places of P and R on a US keyboard.
    fn code(self) -> u32 {
        match self {
            Self::Pause => 0x23,
            Self::Panel => 0x0F,
        }
    }

    fn id(self) -> EventHotKeyId {
        EventHotKeyId {
            signature: SIGNATURE,
            id: self.code(),
        }
    }
}

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

#[repr(C)]
#[derive(Default, PartialEq)]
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
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        wanted: u32,
        actual: *mut u32,
        size: usize,
        actual_size: *mut usize,
        value: *mut c_void,
    ) -> i32;
}

struct Pressed {
    key: HotKey,
    act: Box<dyn Fn()>,
}

/// Works in any app until this is dropped.
pub struct Shortcut {
    registered: *mut c_void,
    handler: *mut c_void,
    pressed: *mut Pressed,
    /// Carbon events belong to the main thread.
    _main_thread: PhantomData<*const ()>,
}

impl Shortcut {
    /// `pressed` is called on the main thread, once for each press. `None` if macOS does not
    /// allow it, usually because another app has the combination, or away from the main thread.
    pub fn register(key: HotKey, pressed: impl Fn() + 'static) -> Option<Self> {
        MainThreadMarker::new()?;
        // From here on, dropping it cleans up whatever there is.
        let mut this = Self {
            registered: ptr::null_mut(),
            handler: ptr::null_mut(),
            pressed: Box::into_raw(Box::new(Pressed {
                key,
                act: Box::new(pressed),
            })),
            _main_thread: PhantomData,
        };
        // SAFETY: this is the main thread. The types and results are only used during the calls,
        // and `pressed` lives until the handler has been removed.
        let is_registered = unsafe {
            let target = GetApplicationEventTarget();
            let data = this.pressed.cast();
            InstallEventHandler(target, on_press, 1, &PRESSED, data, &mut this.handler) == 0
                && RegisterEventHotKey(
                    key.code(),
                    CONTROL_OPTION_COMMAND,
                    key.id(),
                    target,
                    EXCLUSIVE,
                    &mut this.registered,
                ) == 0
        };
        is_registered.then_some(this)
    }
}

impl Drop for Shortcut {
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

extern "C" fn on_press(_: *mut c_void, event: *mut c_void, data: *mut c_void) -> i32 {
    // SAFETY: this is what `register` passed, which outlives the handler.
    let pressed = unsafe { &*data.cast::<Pressed>() };
    // Every handler gets the presses of every hot key of this app.
    if pressed_id(event) != Some(pressed.key.id()) {
        return NOT_HANDLED;
    }
    (pressed.act)();
    0
}

fn pressed_id(event: *mut c_void) -> Option<EventHotKeyId> {
    // `kEventParamDirectObject` and `typeEventHotKeyID`.
    let (name, kind) = (u32::from_be_bytes(*b"----"), u32::from_be_bytes(*b"hkid"));
    let mut id = EventHotKeyId::default();
    // SAFETY: macOS passed this event to the handler, and `id` has the size and layout of what is
    // asked for.
    let status = unsafe {
        GetEventParameter(
            event,
            name,
            kind,
            ptr::null_mut(),
            size_of::<EventHotKeyId>(),
            ptr::null_mut(),
            (&raw mut id).cast(),
        )
    };
    (status == 0).then_some(id)
}
