use std::fmt;

/// Errors crossing a capability port. The wire format only ever carries
/// the `Display` text, exactly like Go's `error.Error()`.
#[derive(Debug, Clone, PartialEq)]
pub enum IpcError {
    /// Coded error mirroring `ipc.Error`: renders `ipc: CODE: message`.
    Coded { code: &'static str, message: String },
    /// Free-form message, rendered verbatim.
    Message(String),
    /// Honest "this backend cannot do that"; never fake success.
    NotSupported,
}

impl IpcError {
    pub fn coded(code: &'static str, message: impl Into<String>) -> Self {
        Self::Coded {
            code,
            message: message.into(),
        }
    }

    pub fn window_not_found() -> Self {
        Self::coded("WINDOW_NOT_FOUND", "window not found")
    }

    pub fn workspace_not_found() -> Self {
        Self::coded("WORKSPACE_NOT_FOUND", "workspace not found")
    }

    pub fn compositor_not_available() -> Self {
        Self::coded(
            "COMPOSITOR_NOT_AVAILABLE",
            "compositor is not available or not running",
        )
    }

    pub fn subscription_failed() -> Self {
        Self::coded(
            "SUBSCRIPTION_FAILED",
            "failed to subscribe to compositor events",
        )
    }

    pub fn operation_failed() -> Self {
        Self::coded("OPERATION_FAILED", "operation failed")
    }
}

impl fmt::Display for IpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Coded { code, message } => write!(f, "ipc: {code}: {message}"),
            Self::Message(message) => write!(f, "{message}"),
            Self::NotSupported => write!(f, "feature not supported on this compositor"),
        }
    }
}

impl std::error::Error for IpcError {}

impl From<String> for IpcError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl From<&str> for IpcError {
    fn from(message: &str) -> Self {
        Self::Message(message.to_string())
    }
}

pub type Result<T> = std::result::Result<T, IpcError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coded_error_renders_like_go() {
        assert_eq!(
            IpcError::window_not_found().to_string(),
            "ipc: WINDOW_NOT_FOUND: window not found"
        );
    }

    #[test]
    fn not_supported_message_matches_go() {
        assert_eq!(
            IpcError::NotSupported.to_string(),
            "feature not supported on this compositor"
        );
    }
}
