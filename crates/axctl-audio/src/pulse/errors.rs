//! Server error codes and client error type, mirroring Go `pulse/errors.go`.

use std::fmt;

pub const ERR_ACCESS: u32 = 1;
pub const ERR_NO_ENTITY: u32 = 5;
pub const ERR_CONNECTION_REFUSED: u32 = 6;
pub const ERR_AUTH_KEY: u32 = 9;
pub const ERR_CONNECTION_TERMINATED: u32 = 11;
pub const ERR_KILLED: u32 = 12;
pub const ERR_VERSION: u32 = 17;
pub const ERR_NOT_SUPPORTED: u32 = 19;
pub const ERR_OBSOLETE: u32 = 22;
pub const ERR_NOT_IMPLEMENTED: u32 = 23;

const ERROR_NAMES: [&str; 27] = [
    "OK",
    "access denied",
    "unknown command",
    "invalid argument",
    "entity exists",
    "no such entity",
    "connection refused",
    "protocol error",
    "timeout",
    "no authentication key",
    "internal error",
    "connection terminated",
    "entity killed",
    "invalid server",
    "module initialization failed",
    "bad state",
    "no data",
    "incompatible protocol version",
    "data too large",
    "operation not supported",
    "unknown error",
    "no such extension",
    "obsolete functionality",
    "missing implementation",
    "client forked",
    "input/output error",
    "device or resource busy",
];

#[derive(Debug, Clone)]
pub enum PulseError {
    /// Server error code reply.
    Server(u32),
    /// Local protocol/parse error carrying its full text.
    Message(String),
    Closed,
    Disconnected(String),
    Timeout,
}

impl PulseError {
    pub fn protocol(detail: &str) -> Self {
        PulseError::Message(format!("pulse: protocol error: {detail}"))
    }
    pub fn is_fatal_connect(&self) -> bool {
        matches!(self, PulseError::Server(_) | PulseError::Message(_))
            && matches!(self, PulseError::Server(_))
            || matches!(self, PulseError::Message(m) if m.starts_with("pulse: protocol error"))
    }
}

impl fmt::Display for PulseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PulseError::Server(code) => {
                if (*code as usize) < ERROR_NAMES.len() {
                    write!(f, "pulse: {}", ERROR_NAMES[*code as usize])
                } else {
                    write!(f, "pulse: error {code}")
                }
            }
            PulseError::Message(m) => write!(f, "{m}"),
            PulseError::Closed => write!(f, "pulse: connection closed"),
            PulseError::Disconnected(detail) => write!(f, "pulse: disconnected: {detail}"),
            PulseError::Timeout => write!(f, "context deadline exceeded"),
        }
    }
}

impl std::error::Error for PulseError {}

pub type Result<T> = std::result::Result<T, PulseError>;
