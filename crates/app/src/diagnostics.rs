//! What the app writes for diagnosis: a few lines on standard error. None of them has anything
//! captured or written by the user, and no library in the app has a logger to write to.

use std::panic;

/// Says only where a panic happened. Its message can quote what was being worked on, as that of a
/// failed `unwrap` does.
pub fn hide_panic_messages() {
    panic::set_hook(Box::new(|info| match info.location() {
        Some(place) => eprintln!(
            "Demonstral had an internal error at {}:{}.",
            place.file(),
            place.line()
        ),
        None => eprintln!("Demonstral had an internal error."),
    }));
}
