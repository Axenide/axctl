//! Network context: netlink observer plus NetworkManager / iwd /
//! wpa_supplicant / systemd-networkd / rfkill backends behind one
//! arbitration facade, ported from Go `pkg/network`.

pub mod backend_iwd;
pub mod backend_networkd;
pub mod backend_nm;
pub mod backend_wpa;
pub mod dbusutil;
pub mod observer;
pub mod rfkill;
pub mod runtime;
pub mod service;
pub mod types;

pub use service::{BackendKind, Options, Service};
pub use types::*;
