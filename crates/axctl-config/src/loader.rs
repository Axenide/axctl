use std::collections::HashSet;
use std::path::Path;

use crate::paths::go_join;
use crate::types::{StartupConfig, TomlConfig};

const MAX_IMPORT_DEPTH: usize = 10;

fn user_home() -> Option<String> {
    std::env::var("HOME").ok().filter(|h| !h.is_empty())
}

/// Pure selection logic for [`default_config_path`], split out for tests.
fn select_default_path(
    xdg: Option<&str>,
    home: Option<&str>,
    home_env: &str,
    primary_exists: bool,
) -> String {
    let primary = match xdg.filter(|d| !d.is_empty()) {
        Some(dir) => go_join(&[dir, "axctl", "config.toml"]),
        None => match home {
            Some(home) => go_join(&[home, ".config", "axctl", "config.toml"]),
            None => go_join(&[home_env, ".config", "axctl", "config.toml"]),
        },
    };
    if primary_exists {
        return primary;
    }
    match home {
        None => primary,
        Some(home) => go_join(&[home, ".local", "share", "ambxst", "axctl.toml"]),
    }
}

/// Resolved default config path: `$XDG_CONFIG_HOME/axctl/config.toml`
/// (or `~/.config/axctl/config.toml`) when present, else the legacy
/// `~/.local/share/ambxst/axctl.toml`.
pub fn default_config_path() -> String {
    let xdg = std::env::var("XDG_CONFIG_HOME").ok();
    let home = user_home();
    let home_env = std::env::var("HOME").unwrap_or_default();
    let primary = select_default_path(xdg.as_deref(), home.as_deref(), &home_env, true);
    let exists = Path::new(&primary).exists();
    select_default_path(xdg.as_deref(), home.as_deref(), &home_env, exists)
}

fn resolve_path(path: &str) -> Result<String, String> {
    let expanded = if let Some(rest) = path.strip_prefix('~') {
        let home = user_home().ok_or_else(|| "cannot determine home directory".to_string())?;
        go_join(&[&home, rest])
    } else {
        path.to_string()
    };
    if Path::new(&expanded).is_absolute() {
        Ok(crate::paths::go_clean(&expanded))
    } else {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        Ok(go_join(&[&cwd.to_string_lossy(), &expanded]))
    }
}

fn glob_matches(pattern: &str) -> Result<Vec<String>, String> {
    // Go's filepath.Glob: `*` never crosses a separator.
    let options = glob::MatchOptions {
        require_literal_separator: true,
        ..Default::default()
    };
    let mut matches: Vec<String> = glob::glob_with(pattern, options)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    matches.sort();
    Ok(matches)
}

/// Loads and merges a TOML configuration file, resolving `include`
/// patterns relative to the importing file. The main file overrides its
/// includes; array fields append.
pub fn load_config(path: &str) -> Result<TomlConfig, String> {
    let resolved = resolve_path(path).map_err(|e| format!("resolving config path: {e}"))?;
    let mut visited = HashSet::new();
    load_recursive(&resolved, &mut visited, 0)
}

fn load_recursive(
    abs_path: &str,
    visited: &mut HashSet<String>,
    depth: usize,
) -> Result<TomlConfig, String> {
    if depth > MAX_IMPORT_DEPTH {
        return Err(format!(
            "max import depth ({MAX_IMPORT_DEPTH}) exceeded at {abs_path}"
        ));
    }
    if visited.contains(abs_path) {
        return Err(format!("circular import detected: {abs_path}"));
    }
    visited.insert(abs_path.to_string());

    let data = std::fs::read_to_string(abs_path).map_err(|e| format!("reading {abs_path}: {e}"))?;
    let mut cfg: TomlConfig =
        toml::from_str(&data).map_err(|e| format!("parsing {abs_path}: {e}"))?;

    if cfg.include.is_empty() {
        return Ok(cfg);
    }

    let base_dir = Path::new(abs_path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut merged = TomlConfig::default();
    for pattern in &cfg.include {
        let resolved_pattern = go_join(&[&base_dir, pattern]);
        let matches = match glob_matches(&resolved_pattern) {
            Ok(matches) => matches,
            Err(err) => {
                println!("[axctl-config] Warning: invalid glob pattern \"{pattern}\": {err}");
                continue;
            }
        };
        if matches.is_empty() {
            println!("[axctl-config] Warning: include \"{pattern}\" matched no files");
            continue;
        }
        for mat in matches {
            let match_abs = match resolve_path(&mat) {
                Ok(abs) => abs,
                Err(_) => continue,
            };
            match load_recursive(&match_abs, visited, depth + 1) {
                Ok(sub) => merge_config(&mut merged, &sub),
                Err(err) => {
                    println!("[axctl-config] Warning: skipping include {mat}: {err}");
                    continue;
                }
            }
        }
    }

    cfg.include = Vec::new();
    merge_config(&mut merged, &cfg);
    Ok(merged)
}

/// All files referenced by the config (main + includes), for the watcher.
pub fn resolve_include_paths(path: &str) -> Vec<String> {
    let resolved = match resolve_path(path) {
        Ok(resolved) => resolved,
        Err(_) => return vec![path.to_string()],
    };
    let mut paths = vec![resolved.clone()];
    let Ok(data) = std::fs::read_to_string(&resolved) else {
        return paths;
    };
    let Ok(cfg) = toml::from_str::<TomlConfig>(&data) else {
        return paths;
    };
    let base_dir = Path::new(&resolved)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut visited = HashSet::from([resolved]);
    collect_include_paths(&base_dir, &cfg.include, &mut visited, 0, &mut paths);
    paths
}

fn collect_include_paths(
    base_dir: &str,
    includes: &[String],
    visited: &mut HashSet<String>,
    depth: usize,
    out: &mut Vec<String>,
) {
    if depth >= MAX_IMPORT_DEPTH {
        return;
    }
    for pattern in includes {
        let resolved_pattern = go_join(&[base_dir, pattern]);
        let Ok(matches) = glob_matches(&resolved_pattern) else {
            continue;
        };
        for mat in matches {
            let Ok(abs) = resolve_path(&mat) else {
                continue;
            };
            if visited.contains(&abs) {
                continue;
            }
            visited.insert(abs.clone());
            out.push(abs.clone());
            let Ok(data) = std::fs::read_to_string(&abs) else {
                continue;
            };
            let Ok(sub) = toml::from_str::<TomlConfig>(&data) else {
                continue;
            };
            let dir = Path::new(&abs)
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            collect_include_paths(&dir, &sub.include, visited, depth + 1, out);
        }
    }
}

/// Overlays `src` onto `dst`: scalars overwrite, arrays append. Note the
/// Go implementation intentionally does not merge `target`,
/// `appearance.layout`, or `animations.workspace_style`.
fn merge_config(dst: &mut TomlConfig, src: &TomlConfig) {
    if let Some(clipboard) = &src.clipboard {
        let d = dst.clipboard.get_or_insert_with(Default::default);
        if clipboard.enabled.is_some() {
            d.enabled = clipboard.enabled;
        }
        if clipboard.history.is_some() {
            d.history = clipboard.history;
        }
    }
    if let Some(audio) = &src.audio {
        let d = dst.audio.get_or_insert_with(Default::default);
        if audio.enabled.is_some() {
            d.enabled = audio.enabled;
        }
        if !audio.backend.is_empty() {
            d.backend = audio.backend.clone();
        }
    }
    if let Some(bluetooth) = &src.bluetooth {
        let d = dst.bluetooth.get_or_insert_with(Default::default);
        if bluetooth.enabled.is_some() {
            d.enabled = bluetooth.enabled;
        }
        if bluetooth.agent_capability.is_some() {
            d.agent_capability = bluetooth.agent_capability.clone();
        }
    }
    if let Some(network) = &src.network {
        let d = dst.network.get_or_insert_with(Default::default);
        if network.enabled.is_some() {
            d.enabled = network.enabled;
        }
        if !network.wifi_backend.is_empty() {
            d.wifi_backend = network.wifi_backend.clone();
        }
        if !network.link_backend.is_empty() {
            d.link_backend = network.link_backend.clone();
        }
        if !network.vpn_backend.is_empty() {
            d.vpn_backend = network.vpn_backend.clone();
        }
        if !network.radio_backend.is_empty() {
            d.radio_backend = network.radio_backend.clone();
        }
    }
    if let Some(appearance) = &src.appearance {
        let d = dst.appearance.get_or_insert_with(Default::default);
        merge_appearance(d, appearance);
    }
    if let Some(general) = &src.general {
        let d = dst.general.get_or_insert_with(Default::default);
        if !general.layout.is_empty() {
            d.layout = general.layout.clone();
        }
        if general.workspace_layouts_enabled {
            d.workspace_layouts_enabled = true;
        }
        if let Some(layouts) = &general.workspace_layouts {
            d.workspace_layouts_enabled = true;
            let entry = d.workspace_layouts.get_or_insert_with(Default::default);
            for (key, layout) in layouts {
                entry.insert(key.clone(), layout.clone());
            }
        }
    }
    if let Some(input) = &src.input {
        let d = dst.input.get_or_insert_with(Default::default);
        if input.keyboard.is_some() {
            d.keyboard = input.keyboard.clone();
        }
    }
    dst.keybinds.extend(src.keybinds.iter().cloned());
    dst.window_rules.extend(src.window_rules.iter().cloned());
    dst.layer_rules.extend(src.layer_rules.iter().cloned());
    if let Some(startup) = &src.startup {
        let d = dst.startup.get_or_insert_with(StartupConfig::default);
        merge_startup_exec(&mut d.exec, &startup.exec);
        merge_startup_exec(&mut d.exec_once, &startup.exec_once);
    }
    merge_startup_exec(&mut dst.exec, &src.exec);
    merge_startup_exec(&mut dst.exec_once, &src.exec_once);
}

fn merge_startup_exec(
    dst: &mut Option<crate::types::ExecList>,
    src: &Option<crate::types::ExecList>,
) {
    let Some(src) = src else {
        return;
    };
    match dst {
        None => *dst = Some(src.clone()),
        Some(existing) => {
            let mut merged: Vec<String> = Vec::new();
            for item in existing.0.iter().chain(src.0.iter()) {
                if !item.is_empty() {
                    merged.push(item.clone());
                }
            }
            if !merged.is_empty() {
                existing.0 = merged;
            }
        }
    }
}

fn merge_appearance(dst: &mut axctl_ipc::ConfigAppearance, src: &axctl_ipc::ConfigAppearance) {
    if let Some(gaps) = &src.gaps {
        let d = dst.gaps.get_or_insert_with(Default::default);
        if gaps.inner.is_some() {
            d.inner = gaps.inner;
        }
        if gaps.outer.is_some() {
            d.outer = gaps.outer;
        }
    }
    if let Some(border) = &src.border {
        let d = dst.border.get_or_insert_with(Default::default);
        if border.width.is_some() {
            d.width = border.width;
        }
        if border.active_color.is_some() {
            d.active_color = border.active_color.clone();
        }
        if border.inactive_color.is_some() {
            d.inactive_color = border.inactive_color.clone();
        }
        if border.rounding.is_some() {
            d.rounding = border.rounding;
        }
    }
    if let Some(opacity) = &src.opacity {
        let d = dst.opacity.get_or_insert_with(Default::default);
        if opacity.active.is_some() {
            d.active = opacity.active;
        }
        if opacity.inactive.is_some() {
            d.inactive = opacity.inactive;
        }
    }
    if let Some(blur) = &src.blur {
        let d = dst.blur.get_or_insert_with(Default::default);
        if blur.enabled.is_some() {
            d.enabled = blur.enabled;
        }
        if blur.size.is_some() {
            d.size = blur.size;
        }
        if blur.passes.is_some() {
            d.passes = blur.passes;
        }
    }
    if let Some(shadow) = &src.shadow {
        let d = dst.shadow.get_or_insert_with(Default::default);
        if shadow.enabled.is_some() {
            d.enabled = shadow.enabled;
        }
        if shadow.size.is_some() {
            d.size = shadow.size;
        }
        if shadow.color.is_some() {
            d.color = shadow.color.clone();
        }
    }
    if let Some(animations) = &src.animations {
        let d = dst.animations.get_or_insert_with(Default::default);
        if animations.enabled.is_some() {
            d.enabled = animations.enabled;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir() -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("axctl-config-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, name: &str, content: &str) -> String {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&path, content).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn default_path_selection() {
        assert_eq!(
            select_default_path(Some("/xdg"), Some("/home/u"), "/home/u", true),
            "/xdg/axctl/config.toml"
        );
        assert_eq!(
            select_default_path(Some("/xdg"), Some("/home/u"), "/home/u", false),
            "/home/u/.local/share/ambxst/axctl.toml"
        );
        assert_eq!(
            select_default_path(None, Some("/home/u"), "/home/u", true),
            "/home/u/.config/axctl/config.toml"
        );
        assert_eq!(
            select_default_path(None, None, "/envhome", true),
            "/envhome/.config/axctl/config.toml"
        );
    }

    #[test]
    fn include_merge_main_wins_arrays_append() {
        let dir = temp_dir();
        write(
            &dir,
            "base.toml",
            r#"
[appearance.gaps]
inner = 2
outer = 4

[[keybinds]]
modifiers = ["SUPER"]
key = "A"
dispatcher = "exec"
argument = "a"
enabled = true
"#,
        );
        let main = write(
            &dir,
            "config.toml",
            r#"
include = ["base.toml"]

[appearance.gaps]
inner = 9

[[keybinds]]
modifiers = ["SUPER"]
key = "B"
dispatcher = "exec"
argument = "b"
enabled = true
"#,
        );
        let cfg = load_config(&main).unwrap();
        let gaps = cfg.appearance.unwrap().gaps.unwrap();
        assert_eq!(gaps.inner, Some(9));
        assert_eq!(gaps.outer, Some(4));
        assert_eq!(cfg.keybinds.len(), 2);
        assert_eq!(cfg.keybinds[0].key, "A");
        assert_eq!(cfg.keybinds[1].key, "B");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn circular_include_is_skipped_with_warning() {
        // Go behavior: the recursive load errors on the cycle, the
        // importer warns and skips it, and the outer load succeeds.
        let dir = temp_dir();
        let a = write(&dir, "a.toml", "include = [\"b.toml\"]\n");
        write(&dir, "b.toml", "include = [\"a.toml\"]\n");
        assert!(load_config(&a).is_ok());
        let self_path = write(&dir, "self.toml", "include = [\"self.toml\"]\n");
        assert!(load_config(&self_path).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_include_paths_lists_all() {
        let dir = temp_dir();
        write(&dir, "base.toml", "[appearance.gaps]\ninner = 1\n");
        let main = write(&dir, "config.toml", "include = [\"base.toml\"]\n");
        let paths = resolve_include_paths(&main);
        assert_eq!(paths.len(), 2);
        assert!(paths[1].ends_with("base.toml"), "{paths:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
