//! Recording engine: the session state machine, what a recording accepts at any moment, and
//! the order of observed events.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

mod event;
mod gate;
mod lifecycle;
mod state;

pub use demonstral_policy::SuspendReason;
pub use event::{
    Action, Bounds, Click, Event, EventSequence, Image, Incomplete, IncompleteCause, Label,
    LabelSource, NoImage, Point, SecureFieldCheck, Target, WindowContext, role_name,
};
pub use gate::{Gate, Interval, NotRecording};
pub use lifecycle::{Change, Gap, Lifecycle, gaps};
pub use state::{Interruption, InvalidTransition, PauseReason, SessionAction, SessionState};
