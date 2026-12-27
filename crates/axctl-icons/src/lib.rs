//! Freedesktop icon-theme resolver: index.theme parsing, directory
//! matching (Fixed/Scalable/Threshold), inheritance, hicolor fallback,
//! and unthemed pixmaps fallback.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::RwLock;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
struct Directory {
    name: String,
    size: i64,
    scale: i64,
    min_size: i64,
    max_size: i64,
    threshold: i64,
    type_name: String,
}

#[derive(Debug, Clone, Default)]
struct Theme {
    directories: Vec<Directory>,
    inherits: Vec<String>,
}

struct Inner {
    theme_name: String,
    data_dirs: Vec<PathBuf>,
    cache: HashMap<String, String>,
    themes: HashMap<String, Theme>,
}

pub struct Resolver {
    inner: RwLock<Inner>,
}

impl Resolver {
    pub fn new() -> Self {
        Self::with_theme_and_dirs(selected_theme(), icon_base_dirs())
    }

    pub fn with_theme_and_dirs(theme_name: String, data_dirs: Vec<PathBuf>) -> Self {
        Self {
            inner: RwLock::new(Inner {
                theme_name,
                data_dirs,
                cache: HashMap::new(),
                themes: HashMap::new(),
            }),
        }
    }

    pub fn theme(&self) -> String {
        self.inner.read().unwrap().theme_name.clone()
    }

    pub fn set_theme(&self, name: &str) {
        let name = name.trim();
        let name = if name.is_empty() { "hicolor" } else { name };
        let mut inner = self.inner.write().unwrap();
        if inner.theme_name != name {
            inner.theme_name = name.to_string();
            inner.cache.clear();
        }
    }

    pub fn resolve(&self, name: &str, size: i64, scale: i64) -> String {
        let name = name.trim();
        if name.is_empty() {
            return String::new();
        }
        if name.starts_with('/') {
            return match std::fs::metadata(name) {
                Ok(info) if !info.is_dir() => name.to_string(),
                _ => String::new(),
            };
        }
        let size = if size <= 0 { 48 } else { size };
        let scale = if scale <= 0 { 1 } else { scale };
        let key = format!("{name}\0{size}\0{scale}");
        let theme_name = {
            let inner = self.inner.read().unwrap();
            if let Some(value) = inner.cache.get(&key) {
                return value.clone();
            }
            inner.theme_name.clone()
        };
        let mut path = self.find(name, size, scale, &theme_name, &mut HashSet::new());
        if path.is_empty() && theme_name != "hicolor" {
            path = self.find(name, size, scale, "hicolor", &mut HashSet::new());
        }
        if path.is_empty() {
            path = self.find_fallback(name);
        }
        {
            let mut inner = self.inner.write().unwrap();
            if inner.cache.len() >= 8192 {
                inner.cache.clear();
            }
            inner.cache.insert(key, path.clone());
        }
        path
    }

    fn find(
        &self,
        name: &str,
        size: i64,
        scale: i64,
        theme_name: &str,
        seen: &mut HashSet<String>,
    ) -> String {
        if theme_name.is_empty() || !seen.insert(theme_name.to_string()) {
            return String::new();
        }
        let theme = self.load_theme(theme_name);
        let data_dirs = self.inner.read().unwrap().data_dirs.clone();
        for pass in 0..2 {
            for base in &data_dirs {
                for dir in &theme.directories {
                    let path = find_in_directory(base, theme_name, dir, name, scale);
                    if !path.is_empty() && (pass == 1 || directory_matches(dir, size, scale)) {
                        return path;
                    }
                }
            }
        }
        for parent in &theme.inherits {
            let path = self.find(name, size, scale, parent, seen);
            if !path.is_empty() {
                return path;
            }
        }
        String::new()
    }

    fn load_theme(&self, name: &str) -> Theme {
        {
            let inner = self.inner.read().unwrap();
            if let Some(theme) = inner.themes.get(name) {
                return theme.clone();
            }
        }
        let mut value = Theme::default();
        let data_dirs = self.inner.read().unwrap().data_dirs.clone();
        for base in &data_dirs {
            let Ok(data) = std::fs::read_to_string(base.join(name).join("index.theme")) else {
                continue;
            };
            let sections = parse_ini(&data);
            let empty = HashMap::new();
            let main = sections.get("Icon Theme").unwrap_or(&empty);
            value.inherits =
                split_comma_list(main.get("Inherits").map(String::as_str).unwrap_or(""));
            for section_name in
                split_comma_list(main.get("Directories").map(String::as_str).unwrap_or(""))
            {
                let Some(section) = sections.get(&section_name) else {
                    continue;
                };
                let get = |key: &str| section.get(key).map(String::as_str).unwrap_or("");
                let size = parse_int(get("Size"), 48);
                value.directories.push(Directory {
                    name: section_name.clone(),
                    size,
                    scale: parse_int(get("Scale"), 1),
                    min_size: parse_int(get("MinSize"), size),
                    max_size: parse_int(get("MaxSize"), size),
                    threshold: parse_int(get("Threshold"), 2),
                    type_name: get("Type").to_string(),
                });
            }
            break;
        }
        if value.inherits.is_empty() && name != "hicolor" {
            value.inherits = vec!["hicolor".to_string()];
        }
        self.inner
            .write()
            .unwrap()
            .themes
            .insert(name.to_string(), value.clone());
        value
    }

    fn find_fallback(&self, name: &str) -> String {
        let data_dirs = self.inner.read().unwrap().data_dirs.clone();
        for base in &data_dirs {
            for ext in [".png", ".svg", ".xpm"] {
                let path = base.join(format!("{name}{ext}"));
                if path.is_file() {
                    return path.to_string_lossy().into_owned();
                }
            }
        }
        String::new()
    }
}

impl Default for Resolver {
    fn default() -> Self {
        Self::new()
    }
}

fn find_in_directory(
    base: &std::path::Path,
    theme_name: &str,
    dir: &Directory,
    name: &str,
    scale: i64,
) -> String {
    if dir.scale != scale {
        return String::new();
    }
    for ext in [".png", ".svg", ".xpm"] {
        let path = base
            .join(theme_name)
            .join(&dir.name)
            .join(format!("{name}{ext}"));
        if path.is_file() {
            return path.to_string_lossy().into_owned();
        }
    }
    String::new()
}

fn directory_matches(dir: &Directory, size: i64, scale: i64) -> bool {
    let target = size * scale;
    let base = dir.size * dir.scale;
    match dir.type_name.to_lowercase().as_str() {
        "fixed" => target == base,
        "scalable" => target >= dir.min_size * dir.scale && target <= dir.max_size * dir.scale,
        _ => {
            let threshold = dir.threshold * dir.scale;
            target >= base - threshold && target <= base + threshold
        }
    }
}

fn icon_base_dirs() -> Vec<PathBuf> {
    let mut result: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut add = |path: PathBuf, result: &mut Vec<PathBuf>| {
        let abs = if path.is_absolute() {
            path
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(&path))
                .unwrap_or(path)
        };
        if seen.insert(abs.clone()) {
            result.push(abs);
        }
    };
    let home = std::env::var("HOME").unwrap_or_default();
    match std::env::var("XDG_DATA_HOME") {
        Ok(xdg) if !xdg.is_empty() => {
            add(PathBuf::from(xdg).join("icons"), &mut result);
        }
        _ => {
            if !home.is_empty() {
                add(PathBuf::from(&home).join(".local/share/icons"), &mut result);
            }
        }
    }
    if !home.is_empty() {
        add(PathBuf::from(&home).join(".icons"), &mut result);
    }
    let data_dirs = match std::env::var("XDG_DATA_DIRS") {
        Ok(value) if !value.is_empty() => value,
        _ => "/usr/local/share:/usr/share".to_string(),
    };
    for base in data_dirs.split(':') {
        add(PathBuf::from(base).join("icons"), &mut result);
    }
    add(PathBuf::from("/usr/share/pixmaps"), &mut result);
    result
}

fn selected_theme() -> String {
    if let Ok(value) = std::env::var("QS_ICON_THEME") {
        let value = value.trim();
        if !value.is_empty() {
            return value.to_string();
        }
    }
    if let Ok(value) = std::env::var("ICON_THEME") {
        let value = value.trim();
        if !value.is_empty() {
            return value.to_string();
        }
    }
    if let Some(output) = command_output_with_timeout(
        "gsettings",
        &["get", "org.gnome.desktop.interface", "icon-theme"],
        Duration::from_secs(2),
    ) {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            let value = text.trim().trim_matches(['\'', '"']);
            if !value.is_empty() {
                return value.to_string();
            }
        }
    }
    "hicolor".to_string()
}

fn command_output_with_timeout(name: &str, args: &[&str], timeout: Duration) -> Option<Output> {
    let mut child = Command::new(name)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout = Vec::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_end(&mut stdout);
                }
                let mut stderr = Vec::new();
                if let Some(mut pipe) = child.stderr.take() {
                    let _ = pipe.read_to_end(&mut stderr);
                }
                return Some(Output {
                    status,
                    stdout,
                    stderr,
                });
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
}

fn parse_ini(data: &str) -> HashMap<String, HashMap<String, String>> {
    let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut section = String::new();
    for raw in data.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw).trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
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
    sections
}

fn split_comma_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

fn parse_int(value: &str, fallback: i64) -> i64 {
    value.parse().unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_theme(root: &std::path::Path) {
        let theme_dir = root.join("testtheme/48x48/apps");
        std::fs::create_dir_all(&theme_dir).unwrap();
        std::fs::write(
            root.join("testtheme/index.theme"),
            "[Icon Theme]\nDirectories=48x48/apps\nInherits=hicolor\n\n[48x48/apps]\nSize=48\nType=Fixed\n",
        )
        .unwrap();
        std::fs::write(theme_dir.join("foot.png"), b"png").unwrap();
        let hicolor_dir = root.join("hicolor/scalable/apps");
        std::fs::create_dir_all(&hicolor_dir).unwrap();
        std::fs::write(
            root.join("hicolor/index.theme"),
            "[Icon Theme]\nDirectories=scalable/apps\n\n[scalable/apps]\nSize=48\nMinSize=16\nMaxSize=256\nType=Scalable\n",
        )
        .unwrap();
        std::fs::write(hicolor_dir.join("fallback-app.svg"), b"svg").unwrap();
    }

    #[test]
    fn resolve_exact_inherited_and_fallback() {
        let dir = std::env::temp_dir().join(format!("axctl-icons-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        write_theme(&dir);
        let resolver = Resolver::with_theme_and_dirs("testtheme".into(), vec![dir.clone()]);
        let exact = resolver.resolve("foot", 48, 1);
        assert!(exact.ends_with("testtheme/48x48/apps/foot.png"), "{exact}");
        let inherited = resolver.resolve("fallback-app", 48, 1);
        assert!(
            inherited.ends_with("hicolor/scalable/apps/fallback-app.svg"),
            "{inherited}"
        );
        assert_eq!(resolver.resolve("missing", 48, 1), "");
        assert_eq!(resolver.resolve("", 48, 1), "");
        let abs = resolver.resolve(&exact, 0, 0);
        assert_eq!(abs, exact);
        resolver.set_theme("hicolor");
        assert_eq!(resolver.theme(), "hicolor");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
