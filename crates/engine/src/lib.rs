//! Recording engine: the session state machine, and the order of observed events.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

mod event;
mod state;

pub use event::{Action, Event, EventSequence};
pub use state::{
    Interruption, InvalidTransition, PauseReason, SessionAction, SessionState, SuspendReason,
};
