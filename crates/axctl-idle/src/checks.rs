//! App/media inhibitor checks ported from Go `appcheck.go` and
//! `media_apps.go`. The media check shells out to `pactl list
//! sink-inputs`, exactly like Go (the native Pulse client in
//! `axctl-audio` may replace this later).

use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::time::{Duration, Instant};

use serde::Serialize;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Serialize)]
pub struct MediaCheck {
    // Field order matches Go's sorted map marshaling ("apps" < "count").
    pub apps: Option<Vec<String>>,
    pub count: i32,
}

fn command_output(name: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut child = std::process::Command::new(name)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(out) = stdout.as_mut() {
            let _ = out.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = reader.join().unwrap_or_default();
                if status.success() {
                    return Ok(out);
                }
                return Err(format!("{name} exited with {status}"));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    return Err(format!("{name} timed out"));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(e.to_string());
            }
        }
    }
}

fn to_lower(s: &str) -> String {
    s.bytes()
        .map(|c| if c.is_ascii_uppercase() { c + 32 } else { c })
        .collect::<Vec<u8>>()
        .into_iter()
        .map(|b| b as char)
        .collect()
}

fn strings_contains(haystack: &str, needle: &str) -> bool {
    haystack.len() >= needle.len() && (needle.is_empty() || haystack.contains(needle))
}

pub(crate) fn app_inhibitor_check(patterns: &[String]) -> BTreeMap<String, bool> {
    let mut patterns_owned: Vec<String> = Vec::new();
    let patterns: &[String] = if patterns.is_empty() {
        patterns_owned.extend(
            [
                "vlc", "mpv", "firefox", "chromium", "chrome", "brave", "vivaldi", "steam",
            ]
            .iter()
            .map(|s| s.to_string()),
        );
        &patterns_owned
    } else {
        patterns
    };

    let mut result: BTreeMap<String, bool> = BTreeMap::new();

    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty()) {
        let apps = check_hyprland_apps(patterns);
        for app in &apps {
            result.insert(app.clone(), true);
        }
        if !apps.is_empty() {
            return result;
        }
    }

    if std::env::var_os("NIRI_SOCKET").is_some_and(|v| !v.is_empty())
        || std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref() == Some("niri")
    {
        let apps = check_niri_apps(patterns);
        for app in &apps {
            result.insert(app.clone(), true);
        }
        if !apps.is_empty() {
            return result;
        }
    }

    let apps = check_proc_apps(patterns);
    for app in &apps {
        result.insert(app.clone(), true);
    }
    result
}

fn check_hyprland_apps(patterns: &[String]) -> Vec<String> {
    let Ok(out) = command_output("hyprctl", &["clients", "-j"]) else {
        return Vec::new();
    };
    let Ok(windows) = serde_json::from_slice::<Vec<HyprWindow>>(&out) else {
        return Vec::new();
    };
    let mut matches = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for w in &windows {
        if w.class.is_empty() {
            continue;
        }
        let lc = to_lower(&w.class);
        for p in patterns {
            if strings_contains(&lc, &to_lower(p)) {
                if seen.insert(w.class.clone()) {
                    matches.push(w.class.clone());
                }
                break;
            }
        }
    }
    matches
}

#[derive(serde::Deserialize)]
struct HyprWindow {
    #[serde(default)]
    class: String,
}

fn check_niri_apps(patterns: &[String]) -> Vec<String> {
    let Ok(out) = command_output("niri", &["msg", "windows"]) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out);
    let mut matches = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("  App ID: ") {
            let app_id = rest.trim_matches('"');
            if app_id.is_empty() {
                continue;
            }
            let lc = to_lower(app_id);
            for p in patterns {
                if strings_contains(&lc, &to_lower(p)) {
                    if seen.insert(app_id.to_string()) {
                        matches.push(app_id.to_string());
                    }
                    break;
                }
            }
        }
    }
    matches
}

fn check_proc_apps(patterns: &[String]) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut matches = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.bytes().next().is_some_and(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(comm) = std::fs::read_to_string(format!("/proc/{name}/comm")) else {
            continue;
        };
        let comm_str = comm.trim();
        let lc = to_lower(comm_str);
        for p in patterns {
            if strings_contains(&lc, &to_lower(p)) {
                if seen.insert(comm_str.to_string()) {
                    matches.push(comm_str.to_string());
                }
                break;
            }
        }
    }
    matches
}

pub(crate) fn check_media_apps() -> MediaCheck {
    let Ok(out) = command_output("pactl", &["list", "sink-inputs"]) else {
        return MediaCheck {
            count: 0,
            apps: None,
        };
    };
    let text = String::from_utf8_lossy(&out);
    if text.trim().is_empty() {
        return MediaCheck {
            count: 0,
            apps: None,
        };
    }

    const BLACKLIST: [&str; 6] = [
        "speech-dispatcher",
        "speech-dispatcher-dummy",
        "sndio",
        "pipewire",
        "wireplumber",
        "galene",
    ];

    let mut count: i32 = 0;
    let mut block = String::new();
    let mut seen: HashSet<String> = HashSet::new();

    let flush = |block: &str, seen: &mut HashSet<String>, count: &mut i32| {
        if !block.is_empty() && sink_input_counts(block) {
            if let Some(app) = extract_app_name(block) {
                if !seen.contains(&app) && !is_blacklisted(&app, &BLACKLIST) {
                    seen.insert(app);
                    *count += 1;
                }
            }
        }
    };

    for line in text.lines() {
        let trimmed = line.trim_start_matches(' ');
        let is_header = trimmed.starts_with("Sink Input #") || trimmed.starts_with("SinkInput #");
        if is_header {
            flush(&block, &mut seen, &mut count);
            block = String::new();
        }
        block.push_str(line);
        block.push('\n');
    }
    flush(&block, &mut seen, &mut count);

    if seen.is_empty() {
        MediaCheck { count, apps: None }
    } else {
        let mut apps: Vec<String> = seen.into_iter().collect();
        apps.sort();
        MediaCheck {
            count,
            apps: Some(apps),
        }
    }
}

fn is_blacklisted(app: &str, blacklist: &[&str]) -> bool {
    let lc = app.to_lowercase();
    blacklist.iter().any(|b| lc.contains(&b.to_lowercase()))
}

fn sink_input_counts(block: &str) -> bool {
    for line in block.lines() {
        let t = line.trim();
        if t.eq_ignore_ascii_case("Corked: yes") || t.eq_ignore_ascii_case("Mute: yes") {
            return false;
        }
    }
    true
}

fn extract_app_name(block: &str) -> Option<String> {
    let mut in_props = false;
    for line in block.lines() {
        let trimmed = line.trim();
        if trimmed == "Properties:" {
            in_props = true;
            continue;
        }
        if !in_props {
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if !line.starts_with('\t') && !line.starts_with(' ') {
            break;
        }
        for prefix in [
            "application.name = ",
            "application.process.binary = ",
            "media.name = ",
        ] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                return Some(rest.trim_matches('"').to_string());
            }
        }
    }
    None
}
