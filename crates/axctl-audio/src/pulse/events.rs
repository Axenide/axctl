//! Subscription events, mirroring Go `pulse/events.go`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

pub type Facility = u32;
pub const FACILITY_SINK: Facility = 0;
pub const FACILITY_SOURCE: Facility = 1;
pub const FACILITY_SINK_INPUT: Facility = 2;
pub const FACILITY_SOURCE_OUTPUT: Facility = 3;
pub const FACILITY_MODULE: Facility = 4;
pub const FACILITY_CLIENT: Facility = 5;
pub const FACILITY_SAMPLE_CACHE: Facility = 6;
pub const FACILITY_SERVER: Facility = 7;
pub const FACILITY_CARD: Facility = 9;

const FACILITY_NAMES: [&str; 10] = [
    "sink",
    "source",
    "sink-input",
    "source-output",
    "module",
    "client",
    "sample-cache",
    "server",
    "",
    "card",
];

pub fn facility_name(f: Facility) -> String {
    if (f as usize) < FACILITY_NAMES.len() && !FACILITY_NAMES[f as usize].is_empty() {
        FACILITY_NAMES[f as usize].to_string()
    } else {
        format!("facility {f}")
    }
}

pub type EventType = u32;
pub const EVENT_NEW: EventType = 0x00;
pub const EVENT_CHANGE: EventType = 0x10;
pub const EVENT_REMOVE: EventType = 0x20;

pub fn event_type_name(t: EventType) -> String {
    match t {
        EVENT_NEW => "new".to_string(),
        EVENT_CHANGE => "change".to_string(),
        EVENT_REMOVE => "remove".to_string(),
        other => format!("type {other}"),
    }
}

pub type Mask = u32;

pub const MASK_SINK: u32 = 1 << FACILITY_SINK;
pub const MASK_SOURCE: u32 = 1 << FACILITY_SOURCE;
pub const MASK_SINK_INPUT: u32 = 1 << FACILITY_SINK_INPUT;
pub const MASK_SOURCE_OUTPUT: u32 = 1 << FACILITY_SOURCE_OUTPUT;
pub const MASK_MODULE: u32 = 1 << FACILITY_MODULE;
pub const MASK_CLIENT: u32 = 1 << FACILITY_CLIENT;
pub const MASK_SAMPLE_CACHE: u32 = 1 << FACILITY_SAMPLE_CACHE;
pub const MASK_SERVER: u32 = 1 << FACILITY_SERVER;
pub const MASK_CARD: u32 = 1 << FACILITY_CARD;
pub const MASK_ALL: u32 = MASK_SINK
    | MASK_SOURCE
    | MASK_SINK_INPUT
    | MASK_SOURCE_OUTPUT
    | MASK_MODULE
    | MASK_CLIENT
    | MASK_SAMPLE_CACHE
    | MASK_SERVER
    | MASK_CARD;

#[derive(Debug, Clone, Copy)]
pub struct Event {
    pub facility: Facility,
    pub event_type: EventType,
    pub index: u32,
}

const SUBSCRIPTION_BUFFER: usize = 64;

pub struct Subscription {
    mask: u32,
    tx: Mutex<Option<mpsc::SyncSender<Event>>>,
    rx: Mutex<Option<mpsc::Receiver<Event>>>,
    closed: AtomicBool,
}

impl Subscription {
    pub fn new(mask: u32) -> Self {
        let (tx, rx) = mpsc::sync_channel(SUBSCRIPTION_BUFFER);
        Self {
            mask,
            tx: Mutex::new(Some(tx)),
            rx: Mutex::new(Some(rx)),
            closed: AtomicBool::new(false),
        }
    }

    pub fn mask(&self) -> u32 {
        self.mask
    }

    pub fn receiver(&self) -> mpsc::Receiver<Event> {
        self.rx
            .lock()
            .unwrap()
            .take()
            .expect("subscription receiver taken once")
    }

    pub fn push(&self, ev: Event) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let guard = self.tx.lock().unwrap();
        if let Some(tx) = guard.as_ref() {
            // Bounded, non-blocking delivery like Go: drop when full.
            let _ = tx.try_send(ev);
        }
    }

    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.tx.lock().unwrap().take();
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

impl std::fmt::Debug for Subscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Subscription")
            .field("mask", &self.mask)
            .finish()
    }
}

pub type SharedSubscription = Arc<Subscription>;
