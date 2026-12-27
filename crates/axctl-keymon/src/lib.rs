//! Modifier-alone evdev detector: a pure state machine plus read-only
//! `/dev/input` readers feeding one shared machine.

pub mod machine;
pub mod monitor;

pub use machine::{Fired, Machine};
pub use monitor::{Monitor, Status};
