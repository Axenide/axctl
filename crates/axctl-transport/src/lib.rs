//! Unix-socket transport shared by daemon and clients.
//!
//! Mirrors `pkg/transport` in the Go implementation: conventional socket
//! path resolution plus `SO_PEERCRED` peer-uid verification.

use std::ffi::c_void;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

/// Resolves the conventional socket path from an environment lookup and a
/// uid. Precedence: `$AXCTL_SOCKET`, then `$XDG_RUNTIME_DIR/axctl.sock`,
/// then `/tmp/axctl-<uid>.sock`. The runtime dir keeps the socket out of
/// the shared `/tmp` namespace, where another local account could squat
/// the path and impersonate the daemon.
pub fn socket_path_from<F: Fn(&str) -> Option<String>>(getenv: F, uid: u32) -> PathBuf {
    if let Some(path) = getenv("AXCTL_SOCKET").filter(|p| !p.is_empty()) {
        return PathBuf::from(path);
    }
    if let Some(runtime) = getenv("XDG_RUNTIME_DIR").filter(|p| !p.is_empty()) {
        return PathBuf::from(runtime).join("axctl.sock");
    }
    PathBuf::from(format!("/tmp/axctl-{uid}.sock"))
}

/// The conventional per-user socket path for this process.
pub fn default_socket_path() -> PathBuf {
    socket_path_from(|key| std::env::var(key).ok(), current_uid())
}

pub fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

/// Reads `SO_PEERCRED` from a socket fd and returns the peer uid.
pub fn peer_uid(fd: std::os::fd::RawFd) -> io::Result<u32> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut libc::ucred as *mut c_void,
            &mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(cred.uid)
}

/// Rejects connections from processes running as a different user. The
/// socket lives in the per-user runtime dir, but this still guards against
/// a listener planted on a legacy `/tmp` path. Error strings match the Go
/// implementation.
pub fn verify_peer_uid(stream: &UnixStream) -> Result<(), String> {
    verify_peer_uid_as(stream.as_raw_fd(), current_uid())
}

pub fn verify_peer_uid_as(fd: std::os::fd::RawFd, uid: u32) -> Result<(), String> {
    match peer_uid(fd) {
        Ok(peer) if peer == uid => Ok(()),
        Ok(peer) => Err(format!("peer uid {peer} is not authorized")),
        Err(err) => Err(format!("peer credentials unavailable: {err}")),
    }
}

/// Connects to the daemon at the conventional socket path.
pub fn dial_default() -> io::Result<UnixStream> {
    UnixStream::connect(default_socket_path())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::os::unix::net::UnixListener;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn socket_path_prefers_override() {
        let path = socket_path_from(env(&[("AXCTL_SOCKET", "/custom/axctl.sock")]), 1000);
        assert_eq!(path, PathBuf::from("/custom/axctl.sock"));
    }

    #[test]
    fn socket_path_prefers_runtime_dir() {
        let path = socket_path_from(
            env(&[("AXCTL_SOCKET", ""), ("XDG_RUNTIME_DIR", "/run/user/1000")]),
            1000,
        );
        assert_eq!(path, PathBuf::from("/run/user/1000/axctl.sock"));
    }

    #[test]
    fn socket_path_falls_back_to_tmp() {
        let path = socket_path_from(env(&[("AXCTL_SOCKET", ""), ("XDG_RUNTIME_DIR", "")]), 1000);
        assert_eq!(path, PathBuf::from("/tmp/axctl-1000.sock"));
    }

    #[test]
    fn verify_peer_uid_accepts_same_user() {
        let dir = std::env::temp_dir().join(format!("axctl-transport-test-{}", std::process::id()));
        let _ = std::fs::remove_file(&dir);
        let listener = UnixListener::bind(&dir).unwrap();
        let client = UnixStream::connect(&dir).unwrap();
        let (accepted, _) = listener.accept().unwrap();
        verify_peer_uid(&accepted).unwrap();
        drop(client);
        drop(listener);
        let _ = std::fs::remove_file(&dir);
    }

    #[test]
    fn verify_peer_uid_rejects_other_user() {
        let (a, _b) = UnixStream::pair().unwrap();
        let err = verify_peer_uid_as(a.as_raw_fd(), current_uid().wrapping_add(1)).unwrap_err();
        assert!(err.contains("is not authorized"), "{err}");
    }
}
