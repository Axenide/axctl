//! Clipboard context: Wayland data-control manager, encrypted history
//! and the combined service. Ported from Go `pkg/clipboard` and
//! `pkg/ipc/wayland/clipboard`.

pub mod history;
pub mod keyring;
pub mod manager;
pub mod service;

pub use history::{Entry, Format, History};
pub use manager::Manager;
pub use service::{ClipboardBindings, ClipboardService};

/// Formats an OS error the way Go's `unix.Errno.Error()` does
/// (lowercase strerror text), for user-visible clipboard errors.
pub(crate) fn go_io_error_text(e: &std::io::Error) -> String {
    if let Some(code) = e.raw_os_error() {
        let text = match code {
            1 => "operation not permitted",
            2 => "no such file or directory",
            5 => "input/output error",
            11 => "resource temporarily unavailable",
            13 => "permission denied",
            17 => "file exists",
            20 => "not a directory",
            21 => "is a directory",
            22 => "invalid argument",
            28 => "no space left on device",
            _ => "",
        };
        if !text.is_empty() {
            return text.to_string();
        }
    }
    let text = e.to_string();
    let text = match text.rfind(" (os error ") {
        Some(idx) => &text[..idx],
        None => &text,
    };
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Reads cryptographically random bytes (Go `crypto/rand` equivalent).
pub(crate) fn random_bytes<const N: usize>() -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; N];
    let mut filled = 0usize;
    while filled < N {
        let rc = unsafe {
            libc::getrandom(
                buf[filled..].as_mut_ptr() as *mut libc::c_void,
                N - filled,
                0,
            )
        };
        if rc < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(format!("read random bytes: {}", go_io_error_text(&e)));
        }
        if rc == 0 {
            return Err("read random bytes: input/output error".to_string());
        }
        filled += rc as usize;
    }
    Ok(buf)
}
