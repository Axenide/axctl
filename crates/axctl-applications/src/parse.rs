use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use super::{Action, Entry};
use crate::exec::split_exec;

pub(crate) fn application_dirs() -> Vec<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let data_home = match std::env::var("XDG_DATA_HOME") {
        Ok(value) if !value.is_empty() => value,
        _ => format!("{home}/.local/share"),
    };
    let data_dirs = match std::env::var("XDG_DATA_DIRS") {
        Ok(value) if !value.is_empty() => value,
        _ => "/usr/local/share:/usr/share".to_string(),
    };
    let mut result: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |base: &str, result: &mut Vec<String>| {
        if base.is_empty() {
            return;
        }
        let path = absolute_join(base, "applications");
        if seen.insert(path.clone()) {
            result.push(path);
        }
    };
    add(&data_home, &mut result);
    for base in data_dirs.split(':') {
        add(base.trim(), &mut result);
    }
    result
}

fn absolute_join(base: &str, elem: &str) -> String {
    let joined = if base.ends_with('/') {
        format!("{base}{elem}")
    } else {
        format!("{base}/{elem}")
    };
    match std::path::Path::new(&joined).canonicalize() {
        Ok(abs) => abs.to_string_lossy().into_owned(),
        Err(_) => {
            // filepath.Abs equivalent: join with cwd and clean.
            if joined.starts_with('/') {
                clean_lexical(&joined)
            } else {
                let cwd = std::env::current_dir()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                clean_lexical(&format!("{cwd}/{joined}"))
            }
        }
    }
}

pub(crate) fn clean_lexical(path: &str) -> String {
    let rooted = path.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for elem in path.split('/') {
        match elem {
            "" | "." => {}
            ".." => {
                if !out.is_empty() && *out.last().unwrap() != ".." {
                    out.pop();
                } else if !rooted {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    let joined = out.join("/");
    if rooted {
        if joined.is_empty() {
            "/".to_string()
        } else {
            format!("/{joined}")
        }
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

pub(crate) fn locale_name() -> String {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            if value.is_empty() {
                continue;
            }
            let value = value.split('.').next().unwrap_or("");
            let value = value.split('@').next().unwrap_or("");
            return value.to_string();
        }
    }
    "C".to_string()
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn localized(values: &HashMap<String, String>, key: &str, locale: &str) -> String {
    if !locale.is_empty() && locale != "C" && locale != "POSIX" {
        let parts: Vec<&str> = locale.split('_').collect();
        for end in (1..=parts.len()).rev() {
            let candidate = format!("{}[{}]", key, parts[..end].join("_"));
            if let Some(value) = values.get(&candidate) {
                return unescape(value);
            }
        }
        let exact = format!("{key}[{locale}]");
        if let Some(value) = values.get(&exact) {
            return unescape(value);
        }
    }
    unescape(values.get(key).map(String::as_str).unwrap_or(""))
}

fn parse_string_list(value: &str) -> Vec<String> {
    let value = value.trim();
    if value.is_empty() {
        return Vec::new();
    }
    value
        .split(';')
        .map(|item| unescape(item.trim()))
        .filter(|item| !item.is_empty())
        .collect()
}

fn parse_bool(value: &str) -> bool {
    value.trim().eq_ignore_ascii_case("true")
}

const MAX_DESKTOP_FILE_SIZE: u64 = 1024 * 1024;

pub(crate) fn parse_entry(path: &Path, id: &str, locale: &str) -> Result<Entry, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_DESKTOP_FILE_SIZE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_DESKTOP_FILE_SIZE {
        return Err(format!(
            "desktop file exceeds 1 MiB limit: {}",
            path.display()
        ));
    }
    let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut section = String::new();
    for raw_line in text.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line).trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            sections.entry(section.clone()).or_default();
            continue;
        }
        if !section.is_empty() {
            if let Some((key, value)) = line.split_once('=') {
                sections
                    .entry(section.clone())
                    .or_default()
                    .insert(key.trim().to_string(), value.trim().to_string());
            }
        }
    }
    let empty = HashMap::new();
    let main = sections.get("Desktop Entry").unwrap_or(&empty);
    if main.get("Type").map(String::as_str) != Some("Application") {
        return Err("not an application entry".to_string());
    }
    let get = |key: &str| main.get(key).map(String::as_str).unwrap_or("");
    let mut entry = Entry {
        id: id.to_string(),
        path: path.to_string_lossy().into_owned(),
        name: localized(main, "Name", locale),
        generic_name: localized(main, "GenericName", locale),
        comment: localized(main, "Comment", locale),
        icon: unescape(get("Icon")),
        exec: unescape(get("Exec")),
        categories: parse_string_list(get("Categories")),
        keywords: parse_string_list(&localized(main, "Keywords", locale)),
        mime_types: parse_string_list(get("MimeType")),
        working_directory: unescape(get("Path")),
        startup_wm_class: unescape(get("StartupWMClass")),
        try_exec: unescape(get("TryExec")),
        dbus_activatable: parse_bool(get("DBusActivatable")),
        no_display: parse_bool(get("NoDisplay")),
        hidden: parse_bool(get("Hidden")),
        terminal: parse_bool(get("Terminal")),
        only_show_in: parse_string_list(get("OnlyShowIn")),
        not_show_in: parse_string_list(get("NotShowIn")),
        ..Default::default()
    };
    entry.command = split_exec(&entry.exec).unwrap_or_default();
    for action_id in parse_string_list(get("Actions")) {
        let Some(group_name) = sections.get(&format!("Desktop Action {action_id}")) else {
            continue;
        };
        entry.actions.push(Action {
            id: action_id.clone(),
            name: localized(group_name, "Name", locale),
            exec: unescape(group_name.get("Exec").map(String::as_str).unwrap_or("")),
        });
    }
    Ok(entry)
}

pub(crate) fn entry_allowed(entry: &Entry) -> bool {
    let current: std::collections::HashSet<String> = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty())
        .collect();
    if !entry.only_show_in.is_empty() {
        if !entry.only_show_in.iter().any(|d| current.contains(d)) {
            return false;
        }
    }
    for desktop in &entry.not_show_in {
        if current.contains(desktop) {
            return false;
        }
    }
    true
}

pub(crate) fn try_exec_available(command: &str) -> bool {
    if command.is_empty() {
        return true;
    }
    if command.contains('/') {
        return std::fs::metadata(command)
            .map(|m| {
                use std::os::unix::fs::PermissionsExt;
                !m.is_dir() && m.permissions().mode() & 0o111 != 0
            })
            .unwrap_or(false);
    }
    crate::catalog::look_path(command).is_some()
}

pub(crate) fn score_entry(entry: &Entry, query: &str) -> i64 {
    let name = entry.name.to_lowercase();
    let command = entry.command.join(" ").to_lowercase();
    let executable = entry
        .command
        .first()
        .map(|c| {
            Path::new(c)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase()
        })
        .unwrap_or_default();
    let comment = entry.comment.to_lowercase();
    let generic = entry.generic_name.to_lowercase();
    let mut score: i64 = 0;
    if name == query {
        score += 100;
    } else if name.starts_with(query) {
        score += 80;
    } else if name.contains(query) {
        score += 60;
    }
    if command.contains(query) {
        score += 40;
    }
    if executable.contains(query) {
        score += 50;
    }
    if comment.contains(query) {
        score += 30;
    }
    if generic.contains(query) {
        score += 25;
    }
    for keyword in &entry.keywords {
        if keyword.to_lowercase().contains(query) {
            score += 20;
            break;
        }
    }
    score
}
