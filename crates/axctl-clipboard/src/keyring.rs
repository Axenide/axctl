//! Clipboard-facing wrapper over the shared `axctl-secrets` Secret
//! Service provider, preserving the clipboard error messages.

use std::fmt;

#[derive(Debug)]
pub enum KeyError {
    NotFound,
    Locked,
    Unavailable,
    Invalid,
    Other(String),
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyError::NotFound => write!(f, "clipboard secret key not found"),
            KeyError::Locked => write!(f, "desktop keyring locked"),
            KeyError::Unavailable => write!(f, "desktop keyring unavailable"),
            KeyError::Invalid => write!(f, "invalid or ambiguous clipboard secret key"),
            KeyError::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for KeyError {}

fn to_clipboard_error(error: axctl_secrets::KeyError) -> KeyError {
    match error {
        axctl_secrets::KeyError::NotFound => KeyError::NotFound,
        axctl_secrets::KeyError::Locked => KeyError::Locked,
        axctl_secrets::KeyError::Unavailable => KeyError::Unavailable,
        axctl_secrets::KeyError::Invalid => KeyError::Invalid,
        axctl_secrets::KeyError::Other(msg) => KeyError::Other(msg),
    }
}

/// Reads (or optionally creates) the clipboard history key without
/// prompting or unlocking.
pub fn secret_key(allow_create: bool) -> Result<Vec<u8>, KeyError> {
    axctl_secrets::secret_key("clipboard-history-key-v1", allow_create).map_err(to_clipboard_error)
}
