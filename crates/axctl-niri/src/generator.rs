use axctl_ipc::{
    ConfigAppearance, ConfigGenerator, ConfigKeybinds, Keybind, LayerRule, WindowRule,
};

pub struct Generator;

fn niri_kdl_color(hex_str: &str) -> String {
    if hex_str.is_empty() {
        return String::new();
    }
    let hex_str = hex_str.strip_prefix('#').unwrap_or(hex_str);
    match hex_str.len() {
        6 => format!("#{hex_str}ff"),
        8 => format!("#{hex_str}"),
        3 | 4 => {
            let mut out = String::from("#");
            for c in hex_str.chars() {
                out.push(c);
                out.push(c);
            }
            if hex_str.len() == 3 {
                out.push_str("ff");
            }
            out
        }
        _ => format!("#{hex_str}"),
    }
}

fn niri_first_color(s: &str) -> String {
    for part in s.split_whitespace() {
        if part.ends_with("deg") {
            continue;
        }
        return niri_parse_color(part);
    }
    String::new()
}

fn niri_parse_color(token: &str) -> String {
    if token.is_empty() {
        return String::new();
    }
    if token.starts_with("rgb(") || token.starts_with("rgba(") {
        let hex = token
            .strip_prefix("rgba(")
            .or_else(|| token.strip_prefix("rgb("))
            .unwrap_or(token);
        let hex = hex.strip_suffix(')').unwrap_or(hex);
        return niri_kdl_color(hex);
    }
    niri_kdl_color(token)
}

fn format_niri_modifiers(mods: &[String]) -> String {
    if mods.is_empty() {
        return String::new();
    }
    mods.iter()
        .map(|m| match m.to_uppercase().as_str() {
            "SUPER" => "Mod".to_string(),
            "CTRL" | "CONTROL" => "Ctrl".to_string(),
            "ALT" => "Alt".to_string(),
            "SHIFT" => "Shift".to_string(),
            _ => m.clone(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn niri_map_key(key: &str) -> Option<String> {
    match key {
        "mouse:272" => return Some("MouseLeft".into()),
        "mouse:273" => return Some("MouseRight".into()),
        "mouse:274" => return Some("MouseMiddle".into()),
        "mouse:275" => return Some("MouseForward".into()),
        "mouse:276" => return Some("MouseBack".into()),
        _ => {}
    }
    if key.starts_with("switch:") || key == "mouse_down" || key == "mouse_up" {
        return None;
    }
    Some(key.to_string())
}

pub(crate) fn kdl_quote(s: &str) -> String {
    if s.is_empty() {
        return "\"\"".to_string();
    }
    if !s.contains([' ', '\t', '"', '\\', '{', '}', '#', '\n']) {
        return format!("\"{s}\"");
    }
    let escaped = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}

fn niri_modifier_self_bind(key: &str, mods: &[String]) -> Option<&'static str> {
    let has = |names: &[&str]| {
        mods.iter()
            .any(|m| names.iter().any(|n| m.eq_ignore_ascii_case(n)))
    };
    match key {
        "Super_L" | "Super_R" => {
            if has(&["SUPER", "MOD"]) {
                return Some(
                    "niri fires binds on press, so binding the modifier key itself would trigger on every Super press and interfere with Super+key combos; niri has no press-Super-alone (release-based) bind support",
                );
            }
        }
        "Alt_L" | "Alt_R" => {
            if has(&["ALT"]) {
                return Some(
                    "niri fires binds on press, so binding the modifier key itself would trigger on every Alt press; niri has no release-based bind support",
                );
            }
        }
        "Control_L" | "Control_R" => {
            if has(&["CTRL", "CONTROL"]) {
                return Some(
                    "niri fires binds on press, so binding the modifier key itself would trigger on every Ctrl press; niri has no release-based bind support",
                );
            }
        }
        "Shift_L" | "Shift_R" => {
            if has(&["SHIFT"]) {
                return Some(
                    "niri fires binds on press, so binding the modifier key itself would trigger on every Shift press; niri has no release-based bind support",
                );
            }
        }
        _ => {}
    }
    None
}

const NIRI_DISPATCHERS: &[(&str, &str)] = &[
    ("exec", "spawn"),
    ("spawn", "spawn"),
    ("close", "close-window"),
    ("close-window", "close-window"),
    ("fullscreen", "fullscreen-window"),
    ("fullscreen-window", "fullscreen-window"),
    ("windowed-fullscreen", "toggle-windowed-fullscreen"),
    ("toggle-windowed-fullscreen", "toggle-windowed-fullscreen"),
    ("maximize", "maximize-window-to-edges"),
    ("maximize-window", "maximize-window-to-edges"),
    ("unmaximize", "maximize-window-to-edges"),
    ("unmaximize-window", "maximize-window-to-edges"),
    ("toggle-floating", "toggle-window-floating"),
    ("togglefloating", "toggle-window-floating"),
    ("toggle-window-floating", "toggle-window-floating"),
    ("focus-column-left", "focus-column-left"),
    ("focus-column-right", "focus-column-right"),
    ("focus-window-up", "focus-window-up"),
    ("focus-window-down", "focus-window-down"),
    ("focus-workspace-up", "focus-workspace-up"),
    ("focus-workspace-down", "focus-workspace-down"),
    ("focus-monitor-left", "focus-monitor-left"),
    ("focus-monitor-right", "focus-monitor-right"),
    ("focus-monitor-up", "focus-monitor-up"),
    ("focus-monitor-down", "focus-monitor-down"),
    ("move-column-left", "move-column-left"),
    ("move-column-right", "move-column-right"),
    ("move-window-up", "move-window-up"),
    ("move-window-down", "move-window-down"),
    ("quit", "quit"),
    ("do-screen-transition", "do-screen-transition"),
    ("switch-preset-column-width", "switch-preset-column-width"),
    ("switch-preset-window-height", "switch-preset-window-height"),
    ("reset-window-height", "reset-window-height"),
    ("center-column", "center-column"),
    ("center-window", "center-window"),
    ("consume-window-into-column", "consume-window-into-column"),
    ("expel-window-from-column", "expel-window-from-column"),
    (
        "toggle-column-tabbed-display",
        "toggle-column-tabbed-display",
    ),
];

fn is_numeric(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Returns (reference, direction): dir +1/-1 for relative, 0 absolute.
fn niri_workspace_target(arg: &str) -> Option<(String, i32)> {
    let rel = arg.strip_prefix('e').unwrap_or(arg);
    if rel.len() > 1 && (rel.starts_with('+') || rel.starts_with('-')) && is_numeric(&rel[1..]) {
        return Some((String::new(), if rel.starts_with('+') { 1 } else { -1 }));
    }
    match arg {
        "" | "previous" | "empty" | "reset" | "all" => return None,
        _ => {}
    }
    if arg.starts_with("mousetoward") || (!is_numeric(arg) && arg.contains([' ', '\t'])) {
        return None;
    }
    Some((arg.to_string(), 0))
}

fn niri_proportion_change(token: &str) -> Option<String> {
    let (sign, body) = if let Some(rest) = token.strip_prefix('+') {
        ("+", rest)
    } else if let Some(rest) = token.strip_prefix('-') {
        ("-", rest)
    } else {
        ("", token)
    };
    let f: f64 = body.parse().ok()?;
    Some(format!("{sign}{}%", (f * 100.0 + 0.5) as i64))
}

fn is_niri_size_change(s: &str) -> bool {
    let body = s.strip_suffix('%').unwrap_or(s);
    let numeric = is_numeric(body.strip_prefix('+').unwrap_or(body))
        || is_numeric(body.strip_prefix('-').unwrap_or(body));
    if !numeric {
        return false;
    }
    if s.ends_with('%') {
        return true;
    }
    s.parse::<i64>().is_ok()
}

fn format_niri_action(name: &str, arg: &str) -> String {
    if arg.is_empty() {
        return name.to_string();
    }
    if let Ok(i) = arg.parse::<i64>() {
        return format!("{name} {i}");
    }
    format!("{name} {}", kdl_quote(arg))
}

fn niri_map_dispatcher(d: &str, arg: &str) -> Option<String> {
    if d.is_empty() {
        return None;
    }
    match d {
        "killactive" => return Some("close-window".into()),
        "exit" => return Some("quit".into()),
        "fullscreen" => {
            return Some(match arg {
                "1" => "maximize-window-to-edges".to_string(),
                "2" => "toggle-windowed-fullscreen".to_string(),
                _ => "fullscreen-window".to_string(),
            });
        }
        "movefocus" => {
            return Some(match arg {
                "l" => "focus-column-left".to_string(),
                "r" => "focus-column-right".to_string(),
                "u" => "focus-window-up".to_string(),
                "d" => "focus-window-down".to_string(),
                _ => return None,
            });
        }
        "movewindow" => {
            return Some(match arg {
                "l" => "consume-or-expel-window-left".to_string(),
                "r" => "consume-or-expel-window-right".to_string(),
                "u" => "move-window-up".to_string(),
                "d" => "move-window-down".to_string(),
                _ => return None,
            });
        }
        "workspace" => {
            let (reference, dir) = niri_workspace_target(arg)?;
            if dir > 0 {
                return Some("focus-workspace-down".into());
            }
            if dir < 0 {
                return Some("focus-workspace-up".into());
            }
            return Some(format_niri_action("focus-workspace", &reference));
        }
        "movetoworkspace" => {
            let (reference, dir) = niri_workspace_target(arg)?;
            if dir > 0 {
                return Some("move-window-to-workspace-down".into());
            }
            if dir < 0 {
                return Some("move-window-to-workspace-up".into());
            }
            return Some(format_niri_action("move-window-to-workspace", &reference));
        }
        "movetoworkspacesilent" => {
            let (reference, dir) = niri_workspace_target(arg)?;
            if dir > 0 {
                return Some("move-window-to-workspace-down focus=false".into());
            }
            if dir < 0 {
                return Some("move-window-to-workspace-up focus=false".into());
            }
            return Some(format!(
                "{} focus=false",
                format_niri_action("move-window-to-workspace", &reference)
            ));
        }
        "resizeactive" => {
            let fields: Vec<&str> = arg.split_whitespace().collect();
            let dx: i64 = fields.first().and_then(|s| s.parse().ok()).unwrap_or(0);
            let dy: i64 = fields.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
            if dx != 0 {
                return Some(format!(
                    "set-column-width {}",
                    kdl_quote(&format!("{dx:+}"))
                ));
            }
            if dy != 0 {
                return Some(format!(
                    "set-window-height {}",
                    kdl_quote(&format!("{dy:+}"))
                ));
            }
            return None;
        }
        "layoutmsg" => {
            let fields: Vec<&str> = arg.split_whitespace().collect();
            if fields.is_empty() {
                return None;
            }
            match fields[0] {
                "colresize" => {
                    if fields.len() < 2 {
                        return None;
                    }
                    match fields[1] {
                        "+conf" => return Some("switch-preset-column-width".into()),
                        "-conf" => return Some("switch-preset-column-width-back".into()),
                        _ => {}
                    }
                    if is_niri_size_change(fields[1]) {
                        return Some(format!("set-column-width {}", kdl_quote(fields[1])));
                    }
                    if let Some(pct) = niri_proportion_change(fields[1]) {
                        return Some(format!("set-column-width {}", kdl_quote(&pct)));
                    }
                }
                "promote" | "expel" => return Some("expel-window-from-column".into()),
                "consume" => return Some("consume-window-into-column".into()),
                "center" => return Some("center-column".into()),
                "swapcol" => {
                    if fields.len() > 1 {
                        match fields[1] {
                            "l" => return Some("move-column-left".into()),
                            "r" => return Some("move-column-right".into()),
                            _ => {}
                        }
                    }
                }
                "movecoltoworkspace" => {
                    if fields.len() > 1 {
                        return Some(format_niri_action("move-column-to-workspace", fields[1]));
                    }
                }
                "focus" => {
                    if fields.len() > 1 {
                        return Some(match fields[1] {
                            "l" => "focus-column-left".to_string(),
                            "r" => "focus-column-right".to_string(),
                            "u" => "focus-window-up".to_string(),
                            "d" => "focus-window-down".to_string(),
                            _ => return None,
                        });
                    }
                }
                "movewindowto" => {
                    if fields.len() > 1 {
                        return Some(match fields[1] {
                            "l" => "consume-or-expel-window-left".to_string(),
                            "r" => "consume-or-expel-window-right".to_string(),
                            "u" => "move-window-up".to_string(),
                            "d" => "move-window-down".to_string(),
                            _ => return None,
                        });
                    }
                }
                _ => {}
            }
            return None;
        }
        "togglespecialworkspace" => return None,
        _ => {}
    }
    NIRI_DISPATCHERS
        .iter()
        .find(|(k, _)| *k == d)
        .map(|(_, v)| format_niri_action(v, arg))
}

fn tokenize_shell(s: &str) -> Vec<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_quote: u8 = 0;
    for &c in trimmed.as_bytes() {
        match c {
            _ if in_quote != 0 => {
                if c == in_quote {
                    in_quote = 0;
                } else {
                    cur.push(c as char);
                }
            }
            b'"' | b'\'' => in_quote = c,
            b' ' | b'\t' => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c as char),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn convert_niri_match(m: &str) -> String {
    if m.is_empty() {
        return String::new();
    }
    match m.split_once(':') {
        None => kdl_quote(m),
        Some((prop, val)) => {
            let val = val.trim_matches(['^', '$']);
            // Go: TrimSuffix(TrimPrefix(Trim(s,"^$"),"("),")") — trim all
            // leading '(' / trailing ')' chars after the ^$ trim.
            let val = val.trim_start_matches('(').trim_end_matches(')');
            let prop = if prop == "class" { "app-id" } else { prop };
            if prop == "title" {
                return format!(
                    "app-id={} // title match below\n    title={}",
                    kdl_quote(""),
                    kdl_quote(val)
                );
            }
            format!("{prop}={}", kdl_quote(val))
        }
    }
}

impl ConfigGenerator for Generator {
    fn generate_appearance(&self, config: &ConfigAppearance) -> String {
        let mut b = String::from(
            "// Generated by axctl\n// Include this file from your niri config with: include \"<this-file>\"\n\n",
        );
        b.push_str("layout {\n");
        b.push_str("    background-color \"transparent\"\n");
        if let Some(gaps) = &config.gaps {
            if let Some(inner) = gaps.inner {
                b.push_str(&format!("    gaps {inner}\n"));
            }
        }
        b.push_str("    preset-column-widths {\n");
        b.push_str("        proportion 0.33333\n");
        b.push_str("        proportion 0.5\n");
        b.push_str("        proportion 0.66667\n");
        b.push_str("        proportion 1.0\n");
        b.push_str("    }\n");
        if let Some(border) = &config.border {
            b.push_str("    focus-ring {\n        off\n    }\n");
            b.push_str("    border {\n        on\n");
            if let Some(width) = border.width {
                b.push_str(&format!("        width {width}\n"));
            }
            if let Some(active) = &border.active_color {
                let color = niri_first_color(active);
                if !color.is_empty() {
                    b.push_str(&format!("        active-color {}\n", kdl_quote(&color)));
                }
            }
            if let Some(inactive) = &border.inactive_color {
                let color = niri_first_color(inactive);
                if !color.is_empty() {
                    b.push_str(&format!("        inactive-color {}\n", kdl_quote(&color)));
                }
            }
            b.push_str("    }\n");
        }
        b.push_str("}\n\n");
        b.push_str("overview {\n    workspace-shadow {\n        off\n    }\n}\n\n");
        if let Some(border) = &config.border {
            if let Some(rounding) = border.rounding {
                b.push_str(&format!(
                    "\nwindow-rule {{\n    geometry-corner-radius {rounding}\n    clip-to-geometry true\n}}\n"
                ));
            }
        }
        let mut unsupported: Vec<&str> = Vec::new();
        if config.gaps.as_ref().and_then(|g| g.outer).is_some() {
            unsupported.push("outer gaps (use inner gaps in niri)");
        }
        if config.opacity.is_some() {
            unsupported.push("opacity (niri uses per-app window-rule opacity)");
        }
        if config.blur.is_some() {
            unsupported.push("blur (configure via blur {} block at top level in niri)");
        }
        if config.shadow.is_some() {
            unsupported.push("shadow (configure per-app via window-rule shadow {})");
        }
        if !unsupported.is_empty() {
            b.push_str(&format!(
                "// Not supported in niri static config: {}\n\n",
                unsupported.join("; ")
            ));
        }
        if let Some(animations) = &config.animations {
            if let Some(enabled) = animations.enabled {
                if !enabled {
                    b.push_str("animations {\n    off\n}\n");
                }
            }
        }
        if let Some(layout) = &config.layout {
            if !layout.is_empty() {
                b.push_str(&format!(
                    "// layout switch to {} is not supported by niri (it uses continuous scrolling)\n",
                    crate::transport::go_quote(layout)
                ));
            }
        }
        b
    }

    fn generate_keybinds(&self, config: &ConfigKeybinds) -> String {
        let mut b = String::from("// Generated by axctl (keybinds)\n\nbinds {\n");
        let mut skipped: Vec<String> = Vec::new();

        fn add_bind(b: &mut String, skipped: &mut Vec<String>, kb: &Keybind, comment: &str) {
            if !kb.enabled || kb.key.is_empty() {
                return;
            }
            let Some(key) = niri_map_key(&kb.key) else {
                skipped.push(format!(
                    "{comment} — {} (key {} has no niri equivalent)",
                    kb.dispatcher,
                    crate::transport::go_quote(&kb.key)
                ));
                return;
            };
            if let Some(reason) = niri_modifier_self_bind(&key, &kb.modifiers) {
                skipped.push(format!(
                    "{comment} — {} (key {}: {reason})",
                    kb.dispatcher,
                    crate::transport::go_quote(&kb.key)
                ));
                return;
            }
            let arg = kb.argument.as_str();
            let is_spawn =
                kb.dispatcher.is_empty() || kb.dispatcher == "exec" || kb.dispatcher == "spawn";
            let action = if !is_spawn {
                match niri_map_dispatcher(&kb.dispatcher, arg) {
                    Some(action) => action,
                    None => {
                        skipped.push(format!(
                            "{comment} — {} (dispatcher not supported in niri)",
                            kb.dispatcher
                        ));
                        return;
                    }
                }
            } else {
                String::new()
            };

            let mut combo = format_niri_modifiers(&kb.modifiers);
            if !combo.is_empty() {
                combo.push('+');
            }
            combo.push_str(&key);

            if !kb.flags.is_empty() {
                b.push_str(&format!("    {combo} repeat=false {{\n"));
            } else {
                b.push_str(&format!("    {combo} {{\n"));
            }
            if is_spawn {
                let mut parts = tokenize_shell(arg);
                if parts.is_empty() {
                    parts = vec![arg.to_string()];
                }
                b.push_str("        spawn");
                for part in &parts {
                    b.push_str(&format!(" {}", kdl_quote(part)));
                }
                b.push('\n');
            } else {
                b.push_str(&format!("        {action}\n"));
            }
            b.push_str("    }");
            if !comment.is_empty() {
                b.push_str(&format!(" // {comment}"));
            }
            b.push('\n');
        }

        if let Some(ambxst) = &config.ambxst {
            if let Some(system) = &ambxst.system {
                for (name, kb) in system {
                    add_bind(&mut b, &mut skipped, kb, &format!("Ambxst System: {name}"));
                }
            }
            for (name, kb) in &ambxst.binds {
                add_bind(&mut b, &mut skipped, kb, &format!("Ambxst: {name}"));
            }
        }
        if let Some(custom) = &config.custom {
            for (i, kb) in custom.iter().enumerate() {
                add_bind(&mut b, &mut skipped, kb, &format!("Custom Bind {i}"));
            }
        }
        b.push_str("}\n");
        if !skipped.is_empty() {
            b.push_str(
                "\n// Skipped binds (no niri equivalent — wire these manually if needed):\n",
            );
            for s in &skipped {
                b.push_str(&format!("//   {s}\n"));
            }
        }
        b
    }

    fn generate_window_rules(&self, rules: &[WindowRule]) -> String {
        let mut b = String::from("// Generated by axctl (window rules)\n\n");
        for rule in rules {
            let legacy = !rule.match_.is_empty() && !rule.rule.is_empty();
            let block = rule.float.is_some()
                || rule.no_blur.is_some()
                || rule.no_shadow.is_some()
                || rule.rounding.is_some()
                || rule.border_size.is_some()
                || rule.pin.is_some()
                || rule.fullscreen.is_some()
                || rule.idle_inhibit.is_some()
                || rule.no_screen_share.is_some()
                || rule.move_.is_some()
                || rule.size.is_some();

            if legacy && !block {
                b.push_str(&format!(
                    "window-rule {{\n    match {}\n    {}\n}}\n\n",
                    convert_niri_match(&rule.match_),
                    rule.rule
                ));
                continue;
            }
            if rule.match_.is_empty() {
                continue;
            }
            b.push_str(&format!(
                "window-rule {{\n    match {}\n",
                convert_niri_match(&rule.match_)
            ));
            if let Some(float) = rule.float {
                b.push_str(&format!("    open-floating {}\n", float));
            }
            if let Some(fullscreen) = rule.fullscreen {
                b.push_str(&format!("    open-fullscreen {}\n", fullscreen));
            }
            if let Some(rounding) = rule.rounding {
                b.push_str(&format!("    geometry-corner-radius {rounding}\n"));
            }
            if let Some(border_size) = rule.border_size {
                b.push_str(&format!(
                    "    border {{\n        width {border_size}\n    }}\n"
                ));
            }
            if rule.no_blur == Some(true) {
                b.push_str("    background-effect {\n        off\n    }\n");
            }
            if rule.no_shadow == Some(true) {
                b.push_str("    shadow {\n        off\n    }\n");
            }
            if rule.pin == Some(true) {
                b.push_str("    // niri does not have a pin/sticky concept; map via open-on-workspace as needed\n");
            }
            if rule.idle_inhibit == Some(true) {
                b.push_str("    block-out-from \"screencast\"\n");
            }
            if rule.no_screen_share == Some(true) {
                b.push_str("    block-out-from \"screencast\"\n");
            }
            if let Some(mv) = &rule.move_ {
                if !mv.is_empty() {
                    b.push_str(&format!(
                        "    // move {mv} (use per-output config in niri)\n"
                    ));
                }
            }
            if let Some(size) = &rule.size {
                if !size.is_empty() {
                    b.push_str(&format!(
                        "    // size {size} (use default-window-width/height per-column)\n"
                    ));
                }
            }
            if !rule.rule.is_empty() {
                b.push_str(&format!("    {}\n", rule.rule));
            }
            b.push_str("}\n\n");
        }
        b
    }

    fn generate_layer_rules(&self, rules: &[LayerRule]) -> String {
        let mut b = String::new();
        for rule in rules {
            if rule.namespace.is_empty() {
                continue;
            }
            let mut unsupported: Vec<&str> = Vec::new();
            if rule.no_anim == Some(true) {
                unsupported.push("no_anim");
            }
            if rule.blur == Some(true) {
                unsupported.push("blur");
            }
            if rule.blur_popups == Some(true) {
                unsupported.push("blur_popups");
            }
            if rule.ignore_alpha == Some(true) {
                unsupported.push("ignore_alpha");
            }
            if rule.ignore_zero_alpha == Some(true) {
                unsupported.push("ignore_zero_alpha");
            }
            if rule.no_shadow == Some(true) {
                unsupported.push("no_shadow");
            }
            if rule.place_within_backdrop == Some(true) {
                b.push_str("layer-rule {\n");
                b.push_str(&format!(
                    "    match namespace={}\n",
                    kdl_quote(&rule.namespace)
                ));
                b.push_str("    place-within-backdrop true\n");
                b.push_str("}\n\n");
                if !unsupported.is_empty() {
                    b.push_str(&format!(
                        "// Layer rule {}: unsupported properties ignored in niri: {}\n\n",
                        kdl_quote(&rule.namespace),
                        unsupported.join("; ")
                    ));
                }
                continue;
            }
            if !unsupported.is_empty() {
                b.push_str(&format!(
                    "// Layer rule {}: not supported in niri: {}\n",
                    kdl_quote(&rule.namespace),
                    unsupported.join("; ")
                ));
            } else {
                b.push_str(&format!(
                    "// Layer rule {}: not supported in niri\n",
                    kdl_quote(&rule.namespace)
                ));
            }
        }
        b
    }

    fn generate_startup(&self, exec: &[String], exec_once: &[String]) -> String {
        if exec.is_empty() && exec_once.is_empty() {
            return String::new();
        }
        let mut b = String::from(
            "// Generated by axctl (startup)\n// niri has no exec-recurrent; exec-once maps to spawn-at-startup.\n\n",
        );
        for cmd in exec_once {
            if !cmd.trim().is_empty() {
                b.push_str(&format!("spawn-at-startup {}\n", kdl_quote(cmd)));
            }
        }
        for cmd in exec {
            if !cmd.trim().is_empty() {
                b.push_str(&format!(
                    "// niri does not re-run exec on reload; ignoring: {cmd}\n"
                ));
            }
        }
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axctl_ipc::{Border, ConfigAppearance, Gaps};

    #[test]
    fn appearance_and_keybinds() {
        let config = ConfigAppearance {
            gaps: Some(Gaps {
                inner: Some(8),
                outer: Some(2),
            }),
            border: Some(Border {
                width: Some(2),
                active_color: Some("rgb(87abf8)".into()),
                rounding: Some(12),
                ..Default::default()
            }),
            ..Default::default()
        };
        let out = Generator.generate_appearance(&config);
        assert!(out.contains("    gaps 8\n"), "{out}");
        assert!(out.contains("active-color \"#87abf8ff\""), "{out}");
        assert!(out.contains("geometry-corner-radius 12"), "{out}");
        assert!(out.contains("outer gaps (use inner gaps in niri)"), "{out}");

        let binds = ConfigKeybinds {
            custom: Some(vec![Keybind {
                modifiers: vec!["SUPER".into()],
                key: "Return".into(),
                dispatcher: "exec".into(),
                argument: "foot --enable-features=WaylandWindowDecorations".into(),
                enabled: true,
                ..Default::default()
            }]),
            ..Default::default()
        };
        let out = Generator.generate_keybinds(&binds);
        assert!(out.contains("Mod+Return {"), "{out}");
        assert!(out.contains("spawn \"foot\""), "{out}");
    }

    #[test]
    fn dispatcher_and_match_conversion() {
        assert_eq!(
            niri_map_dispatcher("workspace", "3"),
            Some("focus-workspace 3".to_string())
        );
        assert_eq!(
            niri_map_dispatcher("workspace", "e-1"),
            Some("focus-workspace-up".to_string())
        );
        assert_eq!(
            niri_map_dispatcher("fullscreen", "2"),
            Some("toggle-windowed-fullscreen".to_string())
        );
        assert_eq!(
            niri_map_dispatcher("movewindow", "l").unwrap(),
            "consume-or-expel-window-left"
        );
        assert_eq!(convert_niri_match("class:^foot$"), "app-id=\"foot\"");
        assert_eq!(niri_kdl_color("#abc"), "#aabbccff");
        assert_eq!(niri_parse_color("rgba(11223344)"), "#11223344");
    }
}
