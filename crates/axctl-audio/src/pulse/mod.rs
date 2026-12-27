//! Pure-Rust PulseAudio native-protocol client, ported from Go
//! `pkg/audio/pulse` (itself adapted from gen2brain/pulse, MIT).
//! Passive probing only: sockets are dialed as configured, never
//! auto-spawned.

pub mod client;
pub mod commands;
pub mod config;
pub mod control;
pub mod errors;
pub mod events;
pub mod frame;
pub mod info;
pub mod server;
pub mod tagstruct;
pub mod types;

pub use client::{Client, Options, connect};
pub use errors::PulseError;
pub use events::{Event, Mask, facility_name};
