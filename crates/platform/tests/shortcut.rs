//! Registers the real shortcut for a moment. Carbon works only on the main thread, so this
//! runs without the usual test harness.
//!
//! The press is a made-up event sent within this process. That macOS sends one for the real
//! keys is for a person to check: see SC-01 in `docs/real-mac-checklist.md`.

use std::{cell::Cell, ffi::c_void, ptr, rc::Rc, thread};

use demonstral_platform::Shortcut;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn CreateEvent(
        allocator: *const c_void,
        class: u32,
        kind: u32,
        when: f64,
        attributes: u32,
        event: *mut *mut c_void,
    ) -> i32;
    fn SendEventToEventTarget(event: *mut c_void, target: *mut c_void) -> i32;
    fn ReleaseEvent(event: *mut c_void);
}

/// Sends a keyboard event of this kind to the app. Returns whether something handled it.
fn send(kind: u32) -> bool {
    let mut event = ptr::null_mut();
    // SAFETY: plain values, and the event is released once, after its last use.
    unsafe {
        let class = u32::from_be_bytes(*b"keyb");
        assert_eq!(CreateEvent(ptr::null(), class, kind, 0.0, 0, &mut event), 0);
        let status = SendEventToEventTarget(event, GetApplicationEventTarget());
        ReleaseEvent(event);
        status == 0
    }
}

fn main() {
    const KEY_DOWN: u32 = 1;
    const HOT_KEY_PRESSED: u32 = 5;

    let presses = Rc::new(Cell::new(0));
    let count = presses.clone();
    let shortcut = Shortcut::register(move || count.set(count.get() + 1))
        .expect("no other app, or running Demonstral recording, has the shortcut");
    assert!(send(HOT_KEY_PRESSED));
    assert_eq!(presses.get(), 1);
    assert!(!send(KEY_DOWN), "other keys are not handled");
    assert_eq!(presses.get(), 1);

    assert!(Shortcut::register(|| {}).is_none(), "it is taken");
    assert!(send(HOT_KEY_PRESSED), "the first one still works");
    assert_eq!(presses.get(), 2);

    drop(shortcut);
    assert_eq!(Rc::strong_count(&presses), 1, "nothing is left behind");
    assert!(!send(HOT_KEY_PRESSED));
    assert!(Shortcut::register(|| {}).is_some(), "it is free again");
    assert!(
        thread::spawn(|| Shortcut::register(|| {}).is_none())
            .join()
            .unwrap(),
        "only on the main thread"
    );
    println!("the shortcut can be registered, pressed and released");
}
