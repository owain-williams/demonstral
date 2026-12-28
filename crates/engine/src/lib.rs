//! Recording engine: the session state machine, what a recording accepts at any moment,
//! which screenshots are evidence, and the order of observed events.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

mod event;
mod frames;
mod gate;
mod image;
mod lifecycle;
mod state;

pub use demonstral_policy::SuspendReason;
pub use event::{
    Action, Bounds, Button, Drag, DragPath, Event, EventSequence, Extent, Incomplete,
    IncompleteCause, Interaction, Label, LabelSource, Point, Scroll, SecureFieldCheck, Target,
    WindowContext, role_name,
};
pub use frames::{Begun, Chosen, Closed, Finished, Frames, Gesture, MOST_FRAMES, SCROLL_ENDS};
pub use gate::{Gate, Interval, NotRecording};
pub use image::{Frame, Image, Mapping, NoImage, PixelArea, Scope, ScreenPoint, Screenshot, Shot};
pub use lifecycle::{Change, Gap, Lifecycle, gaps};
pub use state::{Interruption, InvalidTransition, PauseReason, SessionAction, SessionState};
