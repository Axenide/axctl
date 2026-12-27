use std::path::PathBuf;

/// Lexical `filepath.Clean` equivalent for slash paths.
pub(crate) fn go_clean(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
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

/// Lexical `filepath.Join` equivalent: joins with `/` and cleans, so an
/// absolute later element does not discard earlier ones (unlike
/// `Path::join`).
pub(crate) fn go_join(parts: &[&str]) -> String {
    let mut non_empty: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    if non_empty.is_empty() {
        return String::new();
    }
    let mut joined = non_empty.remove(0).to_string();
    for part in non_empty {
        if !joined.ends_with('/') {
            joined.push('/');
        }
        joined.push_str(part);
    }
    go_clean(&joined)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigPaths {
    primary: String,
    alt: String,
}

impl ConfigPaths {
    pub fn primary(&self) -> &str {
        &self.primary
    }

    pub fn alt(&self) -> &str {
        &self.alt
    }

    pub fn new(primary: impl Into<String>, alt: impl Into<String>) -> Self {
        Self {
            primary: primary.into(),
            alt: alt.into(),
        }
    }

    fn only(primary: impl Into<String>) -> Self {
        Self {
            primary: primary.into(),
            alt: String::new(),
        }
    }
}

fn user_home() -> Option<String> {
    std::env::var("HOME").ok().filter(|h| !h.is_empty())
}

fn xdg_config_dir_with(xdg: Option<&str>, home: Option<&str>) -> PathBuf {
    if let Some(dir) = xdg.filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(home) = home {
        return PathBuf::from(home).join(".config");
    }
    PathBuf::from("/tmp")
}

fn legacy_hyprland_path_with_home(home_env: Option<&str>) -> String {
    let home = home_env.filter(|h| !h.is_empty()).unwrap_or("/root");
    go_join(&[home, ".local", "share", "ambxst", "hyprland.conf"])
}

/// Default generated-config output path (legacy Hyprland location).
pub fn default_output_path() -> String {
    legacy_hyprland_path_with_home(std::env::var("HOME").ok().as_deref())
}

fn paths_for_compositor_with(name: &str, xdg_dir: &PathBuf) -> ConfigPaths {
    match name {
        "hyprland" => ConfigPaths::new(
            xdg_dir
                .join("hypr/axctl.generated.conf")
                .to_string_lossy()
                .into_owned(),
            xdg_dir
                .join("hypr/axctl.generated.lua")
                .to_string_lossy()
                .into_owned(),
        ),
        "niri" => ConfigPaths::only(
            xdg_dir
                .join("niri/axctl.generated.kdl")
                .to_string_lossy()
                .into_owned(),
        ),
        "mango" => ConfigPaths::only(
            xdg_dir
                .join("mango/axctl.generated.conf")
                .to_string_lossy()
                .into_owned(),
        ),
        _ => ConfigPaths::only(default_output_path()),
    }
}

/// Default output paths for a backend name.
pub fn paths_for_compositor(name: &str) -> ConfigPaths {
    let xdg = xdg_config_dir_with(
        std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
        user_home().as_deref(),
    );
    paths_for_compositor_with(name, &xdg)
}

fn resolve_target_path_with_home(target: &str, config_dir: &str, home: Option<&str>) -> String {
    if target.is_empty() {
        return String::new();
    }
    if let Some(home) = home.filter(|h| !h.is_empty()) {
        if target == "~" {
            return home.to_string();
        }
        if let Some(rest) = target.strip_prefix("~/") {
            return go_join(&[home, rest]);
        }
    }
    if target.starts_with('/') {
        return target.to_string();
    }
    go_join(&[config_dir, target])
}

/// Expands a `[target]` path: `~` against $HOME, absolute passes
/// through, anything else resolves against the TOML's directory.
pub fn resolve_target_path(target: &str, config_dir: &str) -> String {
    resolve_target_path_with_home(target, config_dir, user_home().as_deref())
}

pub(crate) fn split_hyprland_path(resolved: &str) -> ConfigPaths {
    if let Some(base) = resolved.strip_suffix(".lua") {
        ConfigPaths::new(format!("{base}.conf"), resolved.to_string())
    } else if resolved.ends_with(".conf") {
        ConfigPaths::new(
            resolved.to_string(),
            format!("{}.lua", resolved.strip_suffix(".conf").unwrap()),
        )
    } else {
        ConfigPaths::new(format!("{resolved}.conf"), format!("{resolved}.lua"))
    }
}

fn paths_for_compositor_with_target_env(
    name: &str,
    hyprland_target: &str,
    niri_target: &str,
    mango_target: &str,
    config_dir: &str,
    xdg_dir: &PathBuf,
    home: Option<&str>,
) -> ConfigPaths {
    let override_target = match name {
        "hyprland" => hyprland_target,
        "niri" => niri_target,
        "mango" => mango_target,
        _ => "",
    };
    if override_target.is_empty() {
        return paths_for_compositor_with(name, xdg_dir);
    }
    let resolved = resolve_target_path_with_home(override_target, config_dir, home);
    if name == "hyprland" {
        split_hyprland_path(&resolved)
    } else {
        ConfigPaths::only(resolved)
    }
}

/// Output paths honoring an optional `[target]` section. Empty fields
/// fall back to compositor defaults.
pub fn paths_for_compositor_with_target(
    name: &str,
    hyprland_target: &str,
    niri_target: &str,
    mango_target: &str,
    config_dir: &str,
) -> ConfigPaths {
    let xdg = xdg_config_dir_with(
        std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
        user_home().as_deref(),
    );
    paths_for_compositor_with_target_env(
        name,
        hyprland_target,
        niri_target,
        mango_target,
        config_dir,
        &xdg,
        user_home().as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_target_cases() {
        let home = Some("/home/tester");
        assert_eq!(resolve_target_path_with_home("", "/etc/axctl", home), "");
        assert_eq!(
            resolve_target_path_with_home("~", "/etc/axctl", home),
            "/home/tester"
        );
        assert_eq!(
            resolve_target_path_with_home("~/share/axctl", "/etc/axctl", home),
            "/home/tester/share/axctl"
        );
        assert_eq!(
            resolve_target_path_with_home("/var/lib/axctl/out", "/etc/axctl", home),
            "/var/lib/axctl/out"
        );
        assert_eq!(
            resolve_target_path_with_home("hyprland.lua", "/etc/axctl", home),
            "/etc/axctl/hyprland.lua"
        );
        assert_eq!(
            resolve_target_path_with_home("sub/dir/file.conf", "/etc/axctl", home),
            "/etc/axctl/sub/dir/file.conf"
        );
    }

    #[test]
    fn default_paths_per_compositor() {
        let xdg = PathBuf::from("/cfg");
        let hypr = paths_for_compositor_with("hyprland", &xdg);
        assert_eq!(hypr.primary(), "/cfg/hypr/axctl.generated.conf");
        assert_eq!(hypr.alt(), "/cfg/hypr/axctl.generated.lua");
        let niri = paths_for_compositor_with("niri", &xdg);
        assert_eq!(niri.primary(), "/cfg/niri/axctl.generated.kdl");
        assert_eq!(niri.alt(), "");
        let mango = paths_for_compositor_with("mango", &xdg);
        assert_eq!(mango.primary(), "/cfg/mango/axctl.generated.conf");
    }

    #[test]
    fn hyprland_target_splits() {
        let xdg = PathBuf::from("/cfg");
        let home = Some("/home/tester");
        let got = paths_for_compositor_with_target_env(
            "hyprland",
            "~/.local/share/ambxst/hyprland.lua",
            "",
            "",
            "/anywhere",
            &xdg,
            home,
        );
        assert_eq!(got.alt(), "/home/tester/.local/share/ambxst/hyprland.lua");
        assert_eq!(
            got.primary(),
            "/home/tester/.local/share/ambxst/hyprland.conf"
        );

        let got = paths_for_compositor_with_target_env(
            "hyprland",
            "~/.local/share/ambxst/hyprland.conf",
            "",
            "",
            "/anywhere",
            &xdg,
            home,
        );
        assert_eq!(
            got.primary(),
            "/home/tester/.local/share/ambxst/hyprland.conf"
        );
        assert_eq!(got.alt(), "/home/tester/.local/share/ambxst/hyprland.lua");

        let got = paths_for_compositor_with_target_env(
            "hyprland",
            "~/.local/share/ambxst/hyprland",
            "",
            "",
            "/anywhere",
            &xdg,
            home,
        );
        assert_eq!(
            got.primary(),
            "/home/tester/.local/share/ambxst/hyprland.conf"
        );
        assert_eq!(got.alt(), "/home/tester/.local/share/ambxst/hyprland.lua");

        let got = paths_for_compositor_with_target_env(
            "hyprland",
            "./hyprland.lua",
            "",
            "",
            "/etc/axctl",
            &xdg,
            home,
        );
        assert_eq!(got.alt(), "/etc/axctl/hyprland.lua");
        assert_eq!(got.primary(), "/etc/axctl/hyprland.conf");
    }

    #[test]
    fn wrong_field_target_ignored() {
        let xdg = PathBuf::from("/cfg");
        let got = paths_for_compositor_with_target_env(
            "hyprland",
            "",
            "~/.local/share/ambxst/niri.kdl",
            "",
            "/anywhere",
            &xdg,
            Some("/home/tester"),
        );
        assert_eq!(got.primary(), "/cfg/hypr/axctl.generated.conf");
    }

    #[test]
    fn go_join_and_clean() {
        assert_eq!(
            go_join(&["/etc/axctl", "./hyprland.lua"]),
            "/etc/axctl/hyprland.lua"
        );
        assert_eq!(go_join(&["", ".config", "axctl"]), ".config/axctl");
        assert_eq!(go_clean("/a/b/../c"), "/a/c");
        assert_eq!(go_clean("a//b"), "a/b");
        assert_eq!(go_clean(""), ".");
    }
}
