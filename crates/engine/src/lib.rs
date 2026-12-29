//! Recording engine: the session state machine, what a recording accepts at any moment,
//! which screenshots are evidence, and the order of observed events.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

mod event;
mod frames;
mod gate;
mod gesture;
mod image;
mod lifecycle;
mod state;
mod timeline;

pub use demonstral_policy::SuspendReason;
pub use event::{
    Action, Bounds, CapturedText, Checkpoint, Drag, Event, EventSequence, FocusedControl,
    Incomplete, IncompleteCause, Interaction, Label, LabelSource, Point, Scroll, SecureFieldCheck,
    Target, WindowContext, WindowUsed, before_and_after, is_own_instruction, role_name,
};
pub use frames::{Chosen, Finished, Frames, Held, MOST_FRAMES};
pub use gate::{Gate, Interval, NotRecording};
pub use gesture::{
    Button, CutShort, Extent, Gesture, MOST_PATH_POINTS, Path, Place, SCROLL_ENDS, ScreenArea,
};
pub use image::{Frame, Image, Mapping, NoImage, PixelArea, Scope, ScreenPoint, Screenshot, Shot};
pub use lifecycle::{Change, Gap, Lifecycle, gaps};
pub use state::{Interruption, InvalidTransition, PauseReason, SessionAction, SessionState};
pub use timeline::{IDLE_MS, Item, ItemKind, Position, Timeline};
