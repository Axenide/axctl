//! rfkill sysfs backend (radios), mirroring Go `rfkill.go`. Runs
//! synchronously on the calling thread like Go.

use std::io::Write;
use std::path::Path;

use crate::types::{ERR_NOT_FOUND, ERR_PERMISSION, ERR_UNSUPPORTED, Radio};

pub const BACKEND_RFKILL: &str = "rfkill";

pub struct RfkillBackend {
    pub sysfs_root: String,
    pub dev_path: String,
}

impl Default for RfkillBackend {
    fn default() -> Self {
        Self {
            sysfs_root: "/sys/class/rfkill".to_string(),
            dev_path: "/dev/rfkill".to_string(),
        }
    }
}

fn rfkill_kind(t: i64) -> &'static str {
    match t {
        1 => "wifi",
        2 => "bluetooth",
        3 => "uwb",
        4 => "wimax",
        5 => "wwan",
        6 => "gps",
        7 => "fm",
        8 => "nfc",
        _ => "unknown",
    }
}

fn rfkill_type_for_kind(kind: &str) -> u8 {
    match kind {
        "wifi" => 1,
        "bluetooth" => 2,
        "uwb" => 3,
        "wimax" => 4,
        "wwan" => 5,
        "gps" => 6,
        "fm" => 7,
        "nfc" => 8,
        _ => 0,
    }
}

fn read_int_file(path: &Path) -> i64 {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0)
}

fn read_string_file(path: &Path) -> String {
    std::fs::read_to_string(path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

impl RfkillBackend {
    pub fn radios(&self) -> Result<Vec<crate::types::Radio>, String> {
        let rd = std::fs::read_dir(&self.sysfs_root)
            .map_err(|e| format!("open {}: {}", self.sysfs_root, go_errno(&e)))?;
        let mut out: Vec<Radio> = Vec::new();
        for entry in rd.flatten() {
            if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let dir = entry.path();
            let typ = read_int_file(&dir.join("type"));
            let kind = rfkill_kind(typ).to_string();
            let soft = read_int_file(&dir.join("soft")) != 0;
            let hard = read_int_file(&dir.join("hard")) != 0;
            let name = read_string_file(&dir.join("name"));
            out.push(Radio {
                id: entry.file_name().to_string_lossy().into_owned(),
                kind,
                name: name.clone(),
                device: name,
                powered: !(soft || hard),
                hard,
                backend: BACKEND_RFKILL.to_string(),
            });
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    pub fn probe(&self) -> Result<(), String> {
        self.radios().map(|_| ())
    }

    pub fn set_radio_power(&self, radio: &Radio, powered: bool) -> Result<(), String> {
        if !radio.backend.is_empty() && radio.backend != BACKEND_RFKILL {
            return Err(format!(
                "{ERR_UNSUPPORTED}: radio {} is controlled by {}",
                radio.id, radio.backend
            ));
        }
        let idx = rfkill_index(&radio.id)?;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .open(&self.dev_path)
            .map_err(|e| format!("{ERR_PERMISSION}: open {}: {}", self.dev_path, go_errno(&e)))?;
        let typ = rfkill_type_for_kind(&radio.kind);
        let soft: u8 = if powered { 0 } else { 1 };
        let mut buf = Vec::with_capacity(8);
        buf.extend_from_slice(&(idx as u32).to_le_bytes());
        buf.push(typ);
        buf.push(2);
        buf.push(soft);
        buf.push(0);
        f.write_all(&buf).map_err(|e| {
            format!(
                "{ERR_PERMISSION}: write {}: {}",
                self.dev_path,
                go_errno(&e)
            )
        })?;
        Ok(())
    }
}

fn rfkill_index(id: &str) -> Result<i64, String> {
    let s = id.strip_prefix("rfkill").unwrap_or(id);
    s.parse::<i64>()
        .map_err(|_| format!("{ERR_NOT_FOUND}: invalid rfkill id {id:?}"))
}

pub fn go_errno(e: &std::io::Error) -> String {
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
    e.to_string()
}
