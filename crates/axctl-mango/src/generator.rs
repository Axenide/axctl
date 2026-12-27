//! Config generator, ported from Go `pkg/ipc/mango/generator.go`.

use std::collections::HashMap;

use axctl_ipc::config::{
    ConfigAppearance, ConfigGenerator, ConfigKeybinds, Keybind, LayerRule, WindowRule,
    modifier_self_group,
};

use crate::colors::mango_color;
use crate::ops::{MANGO_KNOWN_LAYOUTS, go_format_float_f};

pub struct Generator {}

pub fn new_generator() -> Generator {
    Generator {}
}

fn mango_config_color(s: &str) -> String {
    if s.is_empty() {
        return "0x000000ff".to_string();
    }
    let c = mango_color(s);
    if c.is_empty() {
        "0x000000ff".to_string()
    } else {
        c
    }
}

fn format_mango_modifiers(mods: &[String]) -> String {
    if mods.is_empty() {
        return "none".to_string();
    }
    let mut mapped: Vec<String> = Vec::new();
    for m in mods {
        let upper = m.to_uppercase();
        match upper.as_str() {
            "SUPER" | "MOD4" | "WIN" => mapped.push("SUPER".to_string()),
            "CTRL" | "CONTROL" => mapped.push("CTRL".to_string()),
            "ALT" => mapped.push("ALT".to_string()),
            "SHIFT" => mapped.push("SHIFT".to_string()),
            _ => mapped.push(upper),
        }
    }
    mapped.join("+")
}

fn mango_dispatchers() -> HashMap<&'static str, &'static str> {
    let mut m: HashMap<&str, &str> = HashMap::new();
    for (k, v) in [
        ("", "spawn_shell"),
        ("exec", "spawn_shell"),
        ("spawn", "spawn_shell"),
        ("close", "killclient"),
        ("killclient", "killclient"),
        ("fullscreen", "togglefullscreen"),
        ("togglefullscreen", "togglefullscreen"),
        ("maximize", "togglemaximizescreen"),
        ("togglemaximizescreen", "togglemaximizescreen"),
        ("togglefloating", "togglefloating"),
        ("toggle-floating", "togglefloating"),
        ("pin", "toggleglobal"),
        ("toggleglobal", "toggleglobal"),
        ("toggle-pin", "toggleglobal"),
        ("move", "move_client"),
        ("workspace", "view"),
        ("movetoworkspace", "tag"),
        ("movetoworkspacesilent", "tagsilent"),
        ("overview", "toggleoverview"),
        ("reload", "reload_config"),
        ("reload_config", "reload_config"),
        ("quit", "quit"),
        ("exit", "quit"),
        ("focusdir-left", "focusdir,left"),
        ("focusdir-right", "focusdir,right"),
        ("focusdir-up", "focusdir,up"),
        ("focusdir-down", "focusdir,down"),
        ("move-left", "move_client,left"),
        ("move-right", "move_client,right"),
        ("move-up", "move_client,up"),
        ("move-down", "move_client,down"),
        ("smartmovewin-left", "smartmovewin,left"),
        ("smartmovewin-right", "smartmovewin,right"),
        ("smartmovewin-up", "smartmovewin,up"),
        ("smartmovewin-down", "smartmovewin,down"),
        ("center", "centerwin"),
        ("centerwin", "centerwin"),
        ("toggle-scratchpad", "toggle_scratchpad"),
        ("toggle_scratchpad", "toggle_scratchpad"),
        ("switch-layout", "switch_layout"),
        ("switch_layout", "switch_layout"),
        ("setlayout", "setlayout"),
        ("incnmaster", "incnmaster"),
        ("setmfact", "setmfact"),
        ("zoom", "zoom"),
        ("switch_proportion_preset", "switch_proportion_preset"),
        ("switch-proportion-preset", "switch_proportion_preset"),
        ("focusmon-left", "focusmon,left"),
        ("focusmon-right", "focusmon,right"),
        ("focusmon-up", "focusmon,up"),
        ("focusmon-down", "focusmon,down"),
        ("focusmon-next", "focusmon,next"),
        ("focusmon-prev", "focusmon,prev"),
        ("tagmon-left", "tagmon,left"),
        ("tagmon-right", "tagmon,right"),
        ("tagmon-up", "tagmon,up"),
        ("tagmon-down", "tagmon,down"),
        ("viewtoleft", "viewtoleft"),
        ("viewtoright", "viewtoright"),
        ("focusstack-next", "focusstack,next"),
        ("focusstack-prev", "focusstack,prev"),
        ("focusstack", "focusstack,next"),
        ("groupfocus-next", "groupfocus,next"),
        ("groupfocus-prev", "groupfocus,prev"),
        ("group-nav-next", "groupfocus,next"),
        ("group-nav-prev", "groupfocus,prev"),
        ("groupjoin-left", "groupjoin,left"),
        ("groupjoin-right", "groupjoin,right"),
        ("minimize", "minimized"),
        ("minimized", "minimized"),
        ("restore-minimized", "restore_minimized"),
        ("toggleoverview", "toggleoverview"),
        ("togglejump", "togglejump"),
        ("togglefakefullscreen", "togglefakefullscreen"),
        ("toggleoverlay", "toggleoverlay"),
        ("toggle-special", "toggle_special_tag"),
        ("toggle_special_tag", "toggle_special_tag"),
        ("switch-keyboard-layout", "switch_keyboard_layout"),
    ] {
        m.insert(k, v);
    }
    m
}

fn bool_str(b: &Option<bool>) -> String {
    match b {
        None => String::new(),
        Some(true) => "1".to_string(),
        Some(false) => "0".to_string(),
    }
}

fn mango_bind_flags(flags: &str) -> String {
    let flags = flags.trim().to_lowercase();
    if flags.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let mut append_flag = |flag: char, out: &mut String| {
        if !out.contains(flag) {
            out.push(flag);
        }
    };
    for token in flags.split(|c| c == '-' || c == '_' || c == '+' || c == ',' || c == ' ') {
        if token.is_empty() {
            continue;
        }
        match token {
            "release" => append_flag('r', &mut out),
            "lock" => append_flag('l', &mut out),
            "pass" => append_flag('p', &mut out),
            "conflict" => append_flag('c', &mut out),
            "sym" => append_flag('s', &mut out),
            _ => {
                for flag in token.chars() {
                    if "rlpcs".contains(flag) {
                        append_flag(flag, &mut out);
                    }
                }
            }
        }
    }
    out
}

fn int_str(i: &Option<i64>) -> String {
    match i {
        None => String::new(),
        Some(v) => v.to_string(),
    }
}

fn float_str(f: &Option<f64>) -> String {
    match f {
        None => String::new(),
        Some(v) => go_format_float_f(*v),
    }
}

fn mango_has_known_layout(name: &str) -> bool {
    MANGO_KNOWN_LAYOUTS.contains(&name)
}

fn mango_tag_animation_direction(style: &str) -> Option<i32> {
    let lower = style.trim().to_lowercase();
    let mut fields = lower.split_whitespace();
    match fields.next() {
        Some("slidefade") => Some(1),
        Some("slidefadevert") => Some(0),
        _ => None,
    }
}

fn mango_workspace_tag_rule(workspace_id: &str, layout: &str) -> Option<String> {
    if workspace_id == "*" {
        if layout.is_empty() || layout.contains([',', '\r', '\n']) {
            return None;
        }
        return Some(format!("tag_rule=id:*,layout_name:{layout}"));
    }
    let (monitor, raw_tag) = workspace_id.split_once(':')?;
    if monitor.is_empty()
        || layout.is_empty()
        || monitor.contains([',', '\r', '\n'])
        || layout.contains([',', '\r', '\n'])
    {
        return None;
    }
    let tag: i32 = raw_tag.parse().ok()?;
    if !(1..=31).contains(&tag) {
        return None;
    }
    Some(format!(
        "tag_rule=id:{tag},monitor_name:{monitor},layout_name:{layout}"
    ))
}

impl ConfigGenerator for Generator {
    fn generate_appearance(&self, config: &ConfigAppearance) -> String {
        let mut b = String::new();
        b.push_str("# Generated by axctl\n");
        b.push_str("# Include this file from your Mango config via `source`.\n\n");

        if let Some(gaps) = &config.gaps {
            if let Some(v) = gaps.inner {
                b.push_str(&format!("gap_inner_horizontal = {v}\n"));
                b.push_str(&format!("gap_inner_vertical = {v}\n"));
            }
            if let Some(v) = gaps.outer {
                b.push_str(&format!("gap_outer_horizontal = {v}\n"));
                b.push_str(&format!("gap_outer_vertical = {v}\n"));
            }
        }
        if let Some(border) = &config.border {
            if let Some(v) = border.width {
                b.push_str(&format!("border_px = {v}\n"));
            }
            if let Some(c) = &border.active_color {
                b.push_str(&format!("focus_color = {}\n", mango_config_color(c)));
            }
            if let Some(c) = &border.inactive_color {
                b.push_str(&format!("border_color = {}\n", mango_config_color(c)));
            }
            if let Some(v) = border.rounding {
                b.push_str(&format!("border_radius = {v}\n"));
            }
        }
        if let Some(opacity) = &config.opacity {
            let v = float_str(&opacity.active);
            if !v.is_empty() {
                b.push_str(&format!("focused_opacity = {v}\n"));
            }
            let v = float_str(&opacity.inactive);
            if !v.is_empty() {
                b.push_str(&format!("unfocused_opacity = {v}\n"));
            }
        }
        if let Some(blur) = &config.blur {
            let v = bool_str(&blur.enabled);
            if !v.is_empty() {
                b.push_str(&format!("blur = {v}\n"));
            }
            if let Some(v) = blur.size {
                b.push_str(&format!("blur_params_radius = {v}\n"));
            }
            if let Some(v) = blur.passes {
                b.push_str(&format!("blur_params_num_passes = {v}\n"));
            }
        }
        if let Some(shadow) = &config.shadow {
            let v = bool_str(&shadow.enabled);
            if !v.is_empty() {
                b.push_str(&format!("shadows = {v}\n"));
            }
            if let Some(v) = shadow.size {
                b.push_str(&format!("shadows_size = {v}\n"));
            }
            if let Some(c) = &shadow.color {
                b.push_str(&format!("shadows_color = {}\n", mango_config_color(c)));
            }
        }
        if let Some(animations) = &config.animations {
            if animations.enabled.is_some() {
                b.push_str(&format!("animations = {}\n", bool_str(&animations.enabled)));
            }
            if let Some(style) = &animations.workspace_style {
                if let Some(direction) = mango_tag_animation_direction(style) {
                    b.push_str(&format!("tag_animation_direction = {direction}\n"));
                }
            }
        }

        if !config.workspace_layouts_enabled && config.workspace_layouts.is_none() {
            if let Some(layout) = &config.layout {
                if mango_has_known_layout(layout) {
                    b.push_str(&format!("tag_rule=id:*,layout_name:{layout}\n"));
                }
            }
        } else if let Some(layouts) = &config.workspace_layouts {
            // BTreeMap iteration is sorted, matching Go's sorted keys.
            for (key, layout) in layouts {
                if let Some(rule) = mango_workspace_tag_rule(key, layout) {
                    b.push_str(&rule);
                    b.push('\n');
                }
            }
        }
        b
    }

    fn generate_keybinds(&self, config: &ConfigKeybinds) -> String {
        let mut b = String::new();
        b.push_str("# Generated by axctl (keybinds)\n");
        b.push_str("# Mango bind syntax: bind=MOD1+MOD2,KEY,COMMAND,ARGS\n\n");
        let mut skipped: Vec<String> = Vec::new();

        fn add_bind(b: &mut String, skipped: &mut Vec<String>, kb: &Keybind, comment: &str) {
            if !kb.enabled || kb.key.is_empty() {
                return;
            }
            if !mango_supports_key(&kb.key) {
                skipped.push(format!(
                    "{comment} — key {:?} is not supported in Mango",
                    kb.key
                ));
                return;
            }
            let mods = format_mango_modifiers(&kb.modifiers);
            let Some((dispatcher, argument)) = mango_map_keybind(kb) else {
                skipped.push(format!(
                    "{comment} — dispatcher {:?} is not supported in Mango",
                    kb.dispatcher
                ));
                return;
            };
            let key = kb.key.to_uppercase();
            let mut flags = mango_bind_flags(&kb.flags);
            if !modifier_self_group(kb).is_empty() && !flags.contains('r') {
                flags.push('r');
            }
            let mut line = format!("bind{flags} = {mods},{key},{dispatcher}");
            if !argument.trim().is_empty() {
                line.push_str(&format!(",{argument}"));
            }
            if !comment.is_empty() {
                line.push_str(&format!(" # {comment}"));
            }
            b.push_str(&line);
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
        if !skipped.is_empty() {
            b.push_str("\n# Skipped binds without a Mango equivalent:\n");
            for item in &skipped {
                b.push_str(&format!("# {item}\n"));
            }
        }
        b
    }

    fn generate_window_rules(&self, rules: &[WindowRule]) -> String {
        let mut b = String::new();
        b.push_str("# Generated by axctl (window rules)\n\n");
        for r in rules {
            let mut params: Vec<String> = Vec::new();
            let mut unsupported: Vec<String> = Vec::new();
            if !r.match_.is_empty() {
                match mango_rule_match(&r.match_) {
                    Some((property, value)) if !value.contains([',', '\r', '\n']) => {
                        params.push(format!("{property}:{value}"));
                    }
                    _ => unsupported.push(format!("match: {}", r.match_)),
                }
            }
            if let Some(v) = &r.float {
                params.push(format!("is_floating:{}", bool01(*v)));
            }
            if let Some(v) = &r.no_blur {
                params.push(format!("no_blur:{}", bool01(*v)));
            }
            if let Some(v) = &r.no_shadow {
                params.push(format!("no_shadow:{}", bool01(*v)));
            }
            if let Some(v) = r.rounding {
                if v == 0 {
                    params.push("no_radius:1".to_string());
                } else {
                    unsupported.push("per-window rounding".to_string());
                }
            }
            if let Some(v) = r.border_size {
                if v == 0 {
                    params.push("no_border:1".to_string());
                } else {
                    unsupported.push("per-window border size".to_string());
                }
            }
            if let Some(v) = &r.pin {
                params.push(format!("is_global:{}", bool01(*v)));
            }
            if let Some(v) = &r.fullscreen {
                params.push(format!("is_fullscreen:{}", bool01(*v)));
            }
            if let Some(v) = &r.idle_inhibit {
                params.push(format!("idle_inhibit_when_focus:{}", bool01(*v)));
            }
            if let Some(v) = &r.no_screen_share {
                params.push(format!("shield_when_capture:{}", bool01(*v)));
            }
            if let Some(mv) = &r.move_ {
                match mango_rule_move(mv) {
                    Ok(parts) => params.extend(parts),
                    Err(_) => unsupported.push(format!("move: {mv}")),
                }
            }
            if let Some(size) = &r.size {
                match mango_rule_size(size) {
                    Ok(parts) => params.extend(parts),
                    Err(_) => unsupported.push(format!("size: {size}")),
                }
            }
            if !r.rule.is_empty() {
                match mango_legacy_window_rule(&r.rule) {
                    Some(parts) => params.extend(parts),
                    None => unsupported.push(format!("legacy rule: {}", r.rule)),
                }
            }
            if !r.action.is_empty() {
                unsupported.push(format!("action: {}", r.action));
            }
            if !r.name.is_empty() {
                unsupported.push(format!("named rule: {}", r.name));
            }
            if !params.is_empty() {
                b.push_str(&format!("window_rule={}\n", params.join(",")));
            }
            if !unsupported.is_empty() {
                b.push_str(&format!(
                    "# Unsupported Mango window rule properties: {}\n",
                    unsupported.join(", ")
                ));
            }
        }
        b
    }

    fn generate_layer_rules(&self, rules: &[LayerRule]) -> String {
        let mut b = String::new();
        b.push_str("# Generated by axctl (layer rules)\n\n");
        for rule in rules {
            if rule.namespace.is_empty() {
                continue;
            }
            if rule.namespace.contains([',', '\r', '\n']) {
                b.push_str(&format!(
                    "# Unsupported Mango layer rule namespace: {}\n",
                    rule.namespace
                ));
                continue;
            }
            let mut params: Vec<String> = vec![format!("layer_name:{}", rule.namespace)];
            let mut unsupported: Vec<String> = Vec::new();
            if let Some(v) = &rule.no_anim {
                params.push(format!("no_animation:{}", bool01(*v)));
            }
            if let Some(v) = &rule.blur {
                params.push(format!("no_blur:{}", bool01(!*v)));
            }
            if let Some(v) = &rule.no_shadow {
                params.push(format!("no_shadow:{}", bool01(*v)));
            }
            if rule.blur_popups.is_some()
                || rule.ignore_alpha.is_some()
                || rule.ignore_zero_alpha.is_some()
                || rule.ignore_alpha_value.is_some()
            {
                unsupported.push("blur popups/alpha controls".to_string());
            }
            if rule.place_within_backdrop.is_some() {
                unsupported.push("place within overview backdrop".to_string());
            }
            b.push_str(&format!("layer_rule={}\n", params.join(",")));
            if !unsupported.is_empty() {
                b.push_str(&format!(
                    "# Unsupported Mango layer rule properties: {}\n",
                    unsupported.join(", ")
                ));
            }
        }
        b
    }

    fn generate_startup(&self, exec: &[String], exec_once: &[String]) -> String {
        if exec.is_empty() && exec_once.is_empty() {
            return String::new();
        }
        let mut b = String::new();
        b.push_str("# Generated by axctl (startup)\n\n");
        for cmd in exec_once {
            if cmd.trim().is_empty() {
                continue;
            }
            b.push_str(&format!("exec_once = {cmd}\n"));
        }
        for cmd in exec {
            if cmd.trim().is_empty() {
                continue;
            }
            b.push_str(&format!("exec = {cmd}\n"));
        }
        b
    }
}

fn bool01(v: bool) -> &'static str {
    if v { "1" } else { "0" }
}

fn mango_supports_key(key: &str) -> bool {
    let key = key.trim();
    if key.is_empty() || key.contains([',', '\r', '\n']) {
        return false;
    }
    let lower = key.to_lowercase();
    lower != "mouse_down" && lower != "mouse_up" && !lower.starts_with("switch:")
}

fn mango_map_keybind(kb: &Keybind) -> Option<(String, String)> {
    let dispatcher = kb.dispatcher.trim().to_lowercase();
    let argument = kb.argument.trim().to_string();
    match dispatcher.as_str() {
        "killactive" => return Some(("killclient".to_string(), String::new())),
        "movefocus" => {
            let dir = mango_keybind_direction(&argument)?;
            return Some(("focusdir".to_string(), dir));
        }
        "movewindow" => {
            let dir = mango_keybind_direction(&argument)?;
            return Some(("exchange_client".to_string(), dir));
        }
        "workspace" => return mango_map_workspace_argument(&argument),
        "resizeactive" => {
            let cleaned: String = argument
                .chars()
                .map(|c| if c == ',' || c == ';' { ' ' } else { c })
                .collect();
            let parts: Vec<&str> = cleaned.split_whitespace().collect();
            if parts.len() != 2 {
                return None;
            }
            let x: i64 = parts[0].parse().ok()?;
            let y: i64 = parts[1].parse().ok()?;
            return Some(("resizewin".to_string(), format!("{x:+},{y:+}")));
        }
        "togglespecialworkspace" => {
            if argument.is_empty() || argument.eq_ignore_ascii_case("special") {
                return Some(("toggle_special_tag".to_string(), String::new()));
            }
            return None;
        }
        "movetoworkspace" => {
            if argument.eq_ignore_ascii_case("special") {
                return Some(("toggle_scratchpad".to_string(), String::new()));
            }
            // fall through to generic dispatcher mapping below
        }
        "layoutmsg" => return mango_map_layout_message(&argument),
        _ => {}
    }
    let mapped = mango_map_dispatcher(&kb.dispatcher)?;
    Some((mapped, argument))
}

fn mango_map_workspace_argument(argument: &str) -> Option<(String, String)> {
    match argument.trim().to_lowercase().as_str() {
        "-1" | "r-1" => Some(("viewtoleft".to_string(), String::new())),
        "+1" | "r+1" => Some(("viewtoright".to_string(), String::new())),
        "e-1" => Some(("viewtoleft_have_client".to_string(), String::new())),
        "e+1" => Some(("viewtoright_have_client".to_string(), String::new())),
        _ => Some(("view".to_string(), argument.trim().to_string())),
    }
}

fn mango_keybind_direction(direction: &str) -> Option<String> {
    match direction.trim().to_lowercase().as_str() {
        "l" | "left" => Some("left".to_string()),
        "r" | "right" => Some("right".to_string()),
        "u" | "up" => Some("up".to_string()),
        "d" | "down" => Some("down".to_string()),
        _ => None,
    }
}

fn mango_map_layout_message(message: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = message.split_whitespace().collect();
    if parts.is_empty() {
        return None;
    }
    match parts[0].to_lowercase().as_str() {
        "center" => {
            if parts.len() == 1 {
                Some(("centerwin".to_string(), String::new()))
            } else {
                None
            }
        }
        "promote" => {
            if parts.len() == 1 {
                Some(("zoom".to_string(), String::new()))
            } else {
                None
            }
        }
        "swapcol" => {
            if parts.len() != 2 {
                return None;
            }
            let dir = mango_keybind_direction(parts[1])?;
            Some(("exchange_client".to_string(), dir))
        }
        "movecoltoworkspace" => {
            if parts.len() != 2 {
                return None;
            }
            parts[1].parse::<i64>().ok()?;
            Some(("tag".to_string(), parts[1].to_string()))
        }
        "colresize" => {
            if parts.len() != 2 {
                return None;
            }
            let change = parts[1].to_lowercase();
            if change == "+conf" {
                return Some(("switch_proportion_preset".to_string(), String::new()));
            }
            if change == "-conf" {
                return None;
            }
            let proportion: f64 = change.parse().ok()?;
            if proportion.is_nan() || proportion.is_infinite() {
                return None;
            }
            if change.starts_with('+') || change.starts_with('-') {
                if proportion.abs() > 0.9 || proportion == 0.0 {
                    return None;
                }
                return Some((
                    "spawn_shell".to_string(),
                    format!("axctl window layout-prop scroller_proportion {change}"),
                ));
            }
            if !(0.1..=1.0).contains(&proportion) {
                return None;
            }
            Some(("set_proportion".to_string(), go_format_float_f(proportion)))
        }
        _ => None,
    }
}

fn mango_map_dispatcher(dispatcher: &str) -> Option<String> {
    let dispatcher = dispatcher.trim().to_lowercase();
    if let Some(mapped) = mango_dispatchers().get(dispatcher.as_str()) {
        return Some(mapped.to_string());
    }
    const PASSTHROUGH: &[&str] = &[
        "focusdir",
        "focusstack",
        "groupfocus",
        "groupjoin",
        "groupleave",
        "killclient",
        "smartkillclient",
        "centerwin",
        "focuslast",
        "setoption",
        "switch_keyboard_layout",
        "setlayout",
        "switch_layout",
        "togglefloating",
        "togglefullscreen",
        "togglefakefullscreen",
        "toggleoverlay",
        "minimized",
        "restore_minimized",
        "toggle_scratchpad",
        "toggle_special_tag",
        "toggleoverview",
        "togglejump",
        "toggleglobal",
        "togglemaximizescreen",
        "switch_proportion_preset",
        "view",
        "tag",
        "tagsilent",
        "viewcrossmon",
        "tagcrossmon",
        "toggletag",
        "toggleview",
        "spawn",
        "spawn_shell",
        "quit",
        "resizewin",
        "movewin",
        "smartmovewin",
        "move_client",
        "exchange_client",
        "set_proportion",
        "focusmon",
        "tagmon",
        "sleep_monitor",
        "wakeup_monitor",
        "reload_config",
        "viewtoleft_have_client",
        "viewtoright_have_client",
    ];
    if PASSTHROUGH.contains(&dispatcher.as_str()) {
        Some(dispatcher)
    } else {
        None
    }
}

fn mango_legacy_window_rule(rule: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = rule.split_whitespace().collect();
    if parts.is_empty() {
        return None;
    }
    if rule.contains(':') && !rule.contains(['\r', '\n']) {
        return Some(vec![rule.to_string()]);
    }
    if parts.len() == 2 {
        return match parts[0].to_lowercase().as_str() {
            "opacity" => Some(vec![
                format!("focused_opacity:{}", parts[1]),
                format!("unfocused_opacity:{}", parts[1]),
            ]),
            "float" | "floating" => Some(vec![format!("is_floating:{}", parts[1])]),
            "fullscreen" => Some(vec![format!("is_fullscreen:{}", parts[1])]),
            _ => None,
        };
    }
    None
}

fn mango_rule_match(m: &str) -> Option<(String, String)> {
    match m.split_once(':') {
        None => Some(("app_id".to_string(), m.trim().to_string())),
        Some((property, value)) => {
            let mut property = property.trim().to_lowercase();
            if property == "class" || property == "appid" {
                property = "app_id".to_string();
            }
            if property != "title" && property != "app_id" {
                return None;
            }
            Some((property, value.trim().to_string()))
        }
    }
}

fn mango_rule_move(mv: &str) -> std::result::Result<Vec<String>, String> {
    let mv = mv.trim();
    if mv.is_empty() {
        return Ok(Vec::new());
    }
    if mv.eq_ignore_ascii_case("center") {
        return Ok(vec!["offset_x:0".to_string(), "offset_y:0".to_string()]);
    }
    Err("absolute pixel positioning has no Mango window-rule equivalent".to_string())
}

fn mango_rule_size(size: &str) -> std::result::Result<Vec<String>, String> {
    let Some((w, h)) = size.trim().split_once('x') else {
        return Err("expected widthxheight".to_string());
    };
    let width = mango_rule_dimension(w)?;
    let height = mango_rule_dimension(h)?;
    Ok(vec![format!("width:{width}"), format!("height:{height}")])
}

fn mango_rule_dimension(raw: &str) -> std::result::Result<String, String> {
    let raw = raw.trim();
    if let Some(pct) = raw.strip_suffix('%') {
        let percent: f64 = pct
            .parse()
            .map_err(|_| format!("invalid percentage dimension {raw:?}"))?;
        if percent <= 0.0 || percent > 100.0 {
            return Err(format!("invalid percentage dimension {raw:?}"));
        }
        return Ok(go_format_float_f(percent / 100.0));
    }
    match raw.parse::<i64>() {
        Ok(v) if v > 0 => Ok(v.to_string()),
        _ => Err(format!("invalid pixel dimension {raw:?}")),
    }
}

#[allow(dead_code)]
fn _unused(_: &Generator) {
    let _ = int_str(&None);
}
