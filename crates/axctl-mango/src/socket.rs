//! Socket path resolution, mirroring Go `pkg/ipc/mango/socket.go`.

use std::path::{Path, PathBuf};
use std::time::Duration;

pub const ERR_NO_SIGNATURE: &str = "MANGO_INSTANCE_SIGNATURE not set";

pub fn session_detected() -> bool {
    if !std::env::var("MANGO_INSTANCE_SIGNATURE")
        .unwrap_or_default()
        .is_empty()
    {
        return true;
    }
    std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .any(|d| d.trim().eq_ignore_ascii_case("mango"))
}

fn runtime_dir() -> String {
    match std::env::var("XDG_RUNTIME_DIR") {
        Ok(d) if !d.is_empty() => d,
        _ => format!("/run/user/{}", unsafe { libc::getuid() }),
    }
}

pub fn resolve_socket_path() -> Result<String, String> {
    let sig = std::env::var("MANGO_INSTANCE_SIGNATURE").unwrap_or_default();
    if sig.is_empty() {
        if !session_detected() {
            return Err(ERR_NO_SIGNATURE.to_string());
        }
        let dir = runtime_dir();
        let mut candidates: Vec<PathBuf> = glob_mango_sockets(&dir);
        candidates.sort_by(|a, b| {
            let ma = std::fs::metadata(a).ok();
            let mb = std::fs::metadata(b).ok();
            match (ma, mb) {
                (Some(ma), Some(mb)) => mb
                    .modified()
                    .unwrap_or(std::time::UNIX_EPOCH)
                    .cmp(&ma.modified().unwrap_or(std::time::UNIX_EPOCH)),
                _ => b.cmp(a),
            }
        });
        for candidate in &candidates {
            if dialable(candidate) {
                return Ok(candidate.to_string_lossy().into_owned());
            }
        }
        return Err(format!(
            "{ERR_NO_SIGNATURE}: no live Mango socket found in {dir}"
        ));
    }
    if Path::new(&sig).is_absolute() {
        return Ok(clean_path(&sig));
    }
    let dir = runtime_dir();
    Ok(Path::new(&dir).join(&sig).to_string_lossy().into_owned())
}

fn glob_mango_sockets(dir: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("mango-") && name.ends_with(".sock") {
            out.push(entry.path());
        }
    }
    out
}

fn dialable(path: &Path) -> bool {
    use std::os::unix::net::UnixStream;
    let _ = Duration::from_millis(250);
    UnixStream::connect(path).is_ok()
}

fn clean_path(p: &str) -> String {
    // filepath.Clean equivalent for absolute paths without trailing
    // slash semantics used by the daemon (paths are already clean in
    // practice).
    let mut parts: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    format!("/{}", parts.join("/"))
}
