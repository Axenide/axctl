use axctl_ipc::{
    ConfigAppearance, ConfigGenerator, ConfigKeybinds, Keybind, LayerRule, WindowRule,
    modifier_self_group,
};

pub struct Generator;

fn bool_str(v: bool) -> &'static str {
    if v { "true" } else { "false" }
}

fn is_valid_hex_part(part: &str) -> bool {
    let hex = part.strip_prefix('#').unwrap_or(part);
    !hex.is_empty() && hex.as_bytes().iter().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn format_hyprland_color(hex_str: &str) -> String {
    if hex_str.is_empty() {
        return "rgba(00000000)".to_string();
    }
    let hex_str = hex_str.strip_prefix('#').unwrap_or(hex_str);
    let bytes = hex_str.as_bytes();
    if bytes.is_empty() || !bytes.iter().all(|b| b.is_ascii_hexdigit()) {
        return "rgba(00000000)".to_string();
    }
    let (mut r, mut g, mut b, mut a): (&[u8], &[u8], &[u8], &[u8]) = (b"00", b"00", b"00", b"ff");
    if bytes.len() >= 6 {
        r = &bytes[0..2];
        g = &bytes[2..4];
        b = &bytes[4..6];
    }
    if bytes.len() == 8 {
        a = &bytes[6..8];
    }
    format!(
        "rgba({}{}{}{})",
        std::str::from_utf8(r).unwrap_or("00"),
        std::str::from_utf8(g).unwrap_or("00"),
        std::str::from_utf8(b).unwrap_or("00"),
        std::str::from_utf8(a).unwrap_or("ff")
    )
}

/// Returns (colors, angle); angle keeps its `deg` suffix, like Go.
pub(crate) fn parse_color_string(s: &str) -> (String, String) {
    if s.is_empty() {
        return (String::new(), String::new());
    }
    let mut colors: Vec<String> = Vec::new();
    let mut angle = String::new();
    for part in s.split_whitespace() {
        if part.ends_with("deg") {
            angle = part.to_string();
            continue;
        }
        if part.starts_with("rgb(") || part.starts_with("rgba(") {
            colors.push(part.to_string());
            continue;
        }
        if (part.starts_with('#') || part.len() == 6 || part.len() == 8) && is_valid_hex_part(part)
        {
            colors.push(format_hyprland_color(part));
        }
    }
    (colors.join(" "), angle)
}

fn color_line_value(raw: &str) -> String {
    let (colors, angle) = parse_color_string(raw);
    if colors.is_empty() {
        return String::new();
    }
    if angle.is_empty() {
        colors
    } else {
        format!("{colors} {angle}")
    }
}

impl ConfigGenerator for Generator {
    fn generate_appearance(&self, config: &ConfigAppearance) -> String {
        let mut out = String::from("general {\n");
        if let Some(gaps) = &config.gaps {
            if let Some(inner) = gaps.inner {
                out.push_str(&format!("    gaps_in = {inner}\n"));
            }
            if let Some(outer) = gaps.outer {
                out.push_str(&format!("    gaps_out = {outer}\n"));
            }
        }
        if let Some(border) = &config.border {
            if let Some(width) = border.width {
                out.push_str(&format!("    border_size = {width}\n"));
            }
            if let Some(active) = &border.active_color {
                let colors = color_line_value(active);
                if !colors.is_empty() {
                    out.push_str(&format!("    col.active_border = {colors}\n"));
                }
            }
            if let Some(inactive) = &border.inactive_color {
                let colors = color_line_value(inactive);
                if !colors.is_empty() {
                    out.push_str(&format!("    col.inactive_border = {colors}\n"));
                }
            }
        }
        if let Some(layout) = &config.layout {
            if !layout.is_empty() {
                out.push_str(&format!("    layout = {layout}\n"));
            }
        }
        out.push_str("}\n\n");

        out.push_str("decoration {\n");
        if let Some(border) = &config.border {
            if let Some(rounding) = border.rounding {
                out.push_str(&format!("    rounding = {rounding}\n"));
            }
        }
        if let Some(opacity) = &config.opacity {
            if let Some(active) = opacity.active {
                out.push_str(&format!("    active_opacity = {active:.2}\n"));
            }
            if let Some(inactive) = opacity.inactive {
                out.push_str(&format!("    inactive_opacity = {inactive:.2}\n"));
            }
        }
        if let Some(shadow) = &config.shadow {
            if let Some(enabled) = shadow.enabled {
                out.push_str("    shadow {\n");
                out.push_str(&format!("        enabled = {}\n", bool_str(enabled)));
                if let Some(size) = shadow.size {
                    out.push_str(&format!("        range = {size}\n"));
                }
                if let Some(color) = &shadow.color {
                    let (color_str, _) = parse_color_string(color);
                    if !color_str.is_empty() {
                        out.push_str(&format!("        color = {color_str}\n"));
                    }
                }
                out.push_str("    }\n");
            }
        }
        out.push_str("    blur {\n");
        if let Some(blur) = &config.blur {
            if let Some(enabled) = blur.enabled {
                out.push_str(&format!("        enabled = {}\n", bool_str(enabled)));
            }
            if let Some(size) = blur.size {
                out.push_str(&format!("        size = {size}\n"));
            }
            if let Some(passes) = blur.passes {
                out.push_str(&format!("        passes = {passes}\n"));
            }
        }
        out.push_str("    }\n");
        out.push_str("}\n\n");

        if let Some(animations) = &config.animations {
            if let Some(enabled) = animations.enabled {
                out.push_str("animations {\n");
                out.push_str(&format!("    enabled = {}\n", bool_str(enabled)));
                if enabled {
                    out.push('\n');
                    out.push_str("    bezier = myBezier, 0.4, 0.0, 0.2, 1.0\n");
                    out.push_str("    animation = windows, 1, 2.5, myBezier, popin 80%\n");
                    out.push_str("    animation = border, 1, 2.5, myBezier\n");
                    out.push_str("    animation = fade, 1, 2.5, myBezier\n");
                    let workspace_style = animations
                        .workspace_style
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("slidefade 20%");
                    out.push_str(&format!(
                        "    animation = workspaces, 1, 2.5, myBezier, {workspace_style}\n"
                    ));
                }
                out.push_str("}\n");
            }
        }
        out
    }

    fn generate_keybinds(&self, config: &ConfigKeybinds) -> String {
        let mut out = String::from(
            "# Generated by axctl ConfigGenerator (Keybinds)\n# Do not edit manually!\n\n",
        );
        fn add_bind(out: &mut String, kb: &Keybind, comment: &str) {
            if !kb.enabled || kb.key.is_empty() {
                return;
            }
            let dispatcher = if kb.dispatcher.is_empty() {
                "exec"
            } else {
                kb.dispatcher.as_str()
            };
            let arg = kb.argument.as_str();
            if dispatcher == "fullscreen" && arg.trim() == "2" {
                out.push_str(&format!(
                    "# skipped: {comment} (fake fullscreen requires Lua dispatchers / Hyprland >= 0.55)\n"
                ));
                return;
            }
            let bind_kw = if kb.key.to_lowercase().starts_with("mouse:") {
                "bindm"
            } else if modifier_self_group(kb) != "" {
                "bindr"
            } else {
                "bind"
            };
            let mut line = format!(
                "{bind_kw} = {}, {}, {}",
                kb.modifiers.join(" "),
                kb.key,
                dispatcher
            );
            if !arg.trim().is_empty() {
                line.push_str(&format!(", {arg}"));
            }
            if !comment.is_empty() {
                line.push_str(&format!(" # {comment}"));
            }
            out.push_str(&line);
            out.push('\n');
        }

        if let Some(ambxst) = &config.ambxst {
            if let Some(system) = &ambxst.system {
                for (name, kb) in system {
                    add_bind(&mut out, kb, &format!("Ambxst System: {name}"));
                }
            }
            for (name, kb) in &ambxst.binds {
                add_bind(&mut out, kb, &format!("Ambxst: {name}"));
            }
        }
        if let Some(custom) = &config.custom {
            for (i, kb) in custom.iter().enumerate() {
                add_bind(&mut out, kb, &format!("Custom Bind {i}"));
            }
        }
        out
    }

    fn generate_window_rules(&self, rules: &[WindowRule]) -> String {
        let mut out = String::from(
            "# Generated by axctl ConfigGenerator (Window Rules)\n# Do not edit manually!\n\n",
        );
        for rule in rules {
            let use_block_syntax = rule.float.is_some()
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

            if use_block_syntax && !rule.match_.is_empty() {
                if !rule.name.is_empty() {
                    out.push_str("windowrule {\n");
                    out.push_str(&format!("    name = {}\n", rule.name));
                    out.push_str(&format!(
                        "    {}\n",
                        convert_match_format(&rule.match_, true)
                    ));
                    push_block_props(&mut out, rule);
                    out.push_str("}\n\n");
                } else {
                    let mut props: Vec<String> = Vec::new();
                    push_inline_props(&mut props, rule);
                    props.push(convert_match_format(&rule.match_, false));
                    out.push_str(&format!("windowrule = {}\n\n", props.join(", ")));
                }
            } else if !rule.match_.is_empty() && !rule.rule.is_empty() {
                out.push_str(&format!("windowrule = {}, {}\n", rule.rule, rule.match_));
            }
        }
        out
    }

    fn generate_layer_rules(&self, rules: &[LayerRule]) -> String {
        let mut out = String::from(
            "# Generated by axctl ConfigGenerator (Layer Rules)\n# Do not edit manually!\n\n",
        );
        for rule in rules {
            if rule.namespace.is_empty() {
                continue;
            }
            let mut props: Vec<String> = Vec::new();
            if rule.no_anim == Some(true) {
                props.push("no_anim on".into());
            }
            if rule.blur == Some(true) {
                props.push("blur on".into());
            }
            if rule.blur_popups == Some(true) {
                props.push("blur_popups on".into());
            }
            if let Some(value) = rule.ignore_alpha_value {
                props.push(format!("ignore_alpha {value:.2}"));
            } else if rule.ignore_alpha == Some(true) {
                props.push("ignore_alpha 0".into());
            }
            if rule.ignore_zero_alpha == Some(true) {
                props.push("ignore_zero_alpha on".into());
            }
            if rule.no_shadow == Some(true) {
                props.push("no_shadow on".into());
            }
            if props.is_empty() {
                continue;
            }
            props.push(format!("match:namespace {}", rule.namespace));
            out.push_str(&format!("layerrule = {}\n\n", props.join(", ")));
        }
        out
    }

    fn generate_startup(&self, exec: &[String], exec_once: &[String]) -> String {
        if exec.is_empty() && exec_once.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        for cmd in exec_once {
            if !cmd.trim().is_empty() {
                out.push_str(&format!("exec-once = {cmd}\n"));
            }
        }
        for cmd in exec {
            if !cmd.trim().is_empty() {
                out.push_str(&format!("exec = {cmd}\n"));
            }
        }
        out
    }
}

fn push_block_props(out: &mut String, rule: &WindowRule) {
    if rule.float == Some(true) {
        out.push_str("    float = on\n");
    }
    if rule.no_blur == Some(true) {
        out.push_str("    no_blur = on\n");
    }
    if rule.no_shadow == Some(true) {
        out.push_str("    no_shadow = on\n");
    }
    if let Some(rounding) = rule.rounding {
        out.push_str(&format!("    rounding = {rounding}\n"));
    }
    if let Some(border_size) = rule.border_size {
        out.push_str(&format!("    border_size = {border_size}\n"));
    }
    if rule.pin == Some(true) {
        out.push_str("    pin = on\n");
    }
    if rule.fullscreen == Some(true) {
        out.push_str("    fullscreen = on\n");
    }
    if rule.idle_inhibit == Some(true) {
        out.push_str("    idle_inhibit = on\n");
    }
    if rule.no_screen_share == Some(true) {
        out.push_str("    no_screen_share = on\n");
    }
    if let Some(mv) = &rule.move_ {
        if !mv.is_empty() {
            out.push_str(&format!("    move = {mv}\n"));
        }
    }
    if let Some(size) = &rule.size {
        if !size.is_empty() {
            out.push_str(&format!("    size = {size}\n"));
        }
    }
}

fn push_inline_props(props: &mut Vec<String>, rule: &WindowRule) {
    if rule.float == Some(true) {
        props.push("float on".into());
    }
    if rule.no_blur == Some(true) {
        props.push("no_blur on".into());
    }
    if rule.no_shadow == Some(true) {
        props.push("no_shadow on".into());
    }
    if let Some(rounding) = rule.rounding {
        props.push(format!("rounding {rounding}"));
    }
    if let Some(border_size) = rule.border_size {
        props.push(format!("border_size {border_size}"));
    }
    if rule.pin == Some(true) {
        props.push("pin on".into());
    }
    if rule.fullscreen == Some(true) {
        props.push("fullscreen on".into());
    }
    if rule.idle_inhibit == Some(true) {
        props.push("idle_inhibit on".into());
    }
    if rule.no_screen_share == Some(true) {
        props.push("no_screen_share on".into());
    }
    if let Some(mv) = &rule.move_ {
        if !mv.is_empty() {
            props.push(format!("move {mv}"));
        }
    }
    if let Some(size) = &rule.size {
        if !size.is_empty() {
            props.push(format!("size {size}"));
        }
    }
}

pub(crate) fn convert_match_format(m: &str, block_syntax: bool) -> String {
    if m.is_empty() {
        return String::new();
    }
    match m.split_once(':') {
        None => {
            if block_syntax {
                format!("match:{m} = {m}")
            } else {
                format!("match:{m} {m}")
            }
        }
        Some((prop, value)) => {
            let value = value.strip_prefix('^').unwrap_or(value);
            let value = value.strip_suffix('$').unwrap_or(value);
            let value = value.trim_matches(['(', ')']);
            if block_syntax {
                format!("match:{prop} = {value}")
            } else {
                format!("match:{prop} {value}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axctl_ipc::{Border, ConfigAppearance, Gaps};

    #[test]
    fn appearance_matches_go_shape() {
        let config = ConfigAppearance {
            gaps: Some(Gaps {
                inner: Some(2),
                outer: Some(4),
            }),
            border: Some(Border {
                width: Some(2),
                active_color: Some("#aad291".into()),
                inactive_color: Some("#000000aa".into()),
                rounding: Some(16),
            }),
            layout: Some("scrolling".into()),
            ..Default::default()
        };
        let out = Generator.generate_appearance(&config);
        assert!(out.contains("    gaps_in = 2\n"), "{out}");
        assert!(
            out.contains("    col.active_border = rgba(aad291ff)\n"),
            "{out}"
        );
        assert!(
            out.contains("    col.inactive_border = rgba(000000aa)\n"),
            "{out}"
        );
        assert!(out.contains("    layout = scrolling\n"), "{out}");
        assert!(out.contains("    rounding = 16\n"), "{out}");
        assert!(out.starts_with("general {\n"), "{out}");
    }

    #[test]
    fn color_parsing() {
        assert_eq!(format_hyprland_color(""), "rgba(00000000)");
        assert_eq!(format_hyprland_color("#ff000080"), "rgba(ff000080)");
        assert_eq!(format_hyprland_color("#ff0000"), "rgba(ff0000ff)");
        let (colors, angle) = parse_color_string("#ff0000 #00ff00 45deg");
        assert_eq!(colors, "rgba(ff0000ff) rgba(00ff00ff)");
        assert_eq!(angle, "45deg");
        assert_eq!(format_hyprland_color("#aééé"), "rgba(00000000)");
        assert_eq!(parse_color_string("#aééé"), (String::new(), String::new()));
        assert_eq!(
            parse_color_string("#gggggg"),
            (String::new(), String::new())
        );
        assert_eq!(parse_color_string("ééé"), (String::new(), String::new()));
    }

    #[test]
    fn keybind_and_rule_generation() {
        let config = ConfigKeybinds {
            custom: Some(vec![Keybind {
                modifiers: vec!["SUPER".into()],
                key: "Return".into(),
                dispatcher: "exec".into(),
                argument: "foot".into(),
                enabled: true,
                ..Default::default()
            }]),
            ..Default::default()
        };
        let out = Generator.generate_keybinds(&config);
        assert!(
            out.contains("bind = SUPER, Return, exec, foot # Custom Bind 0\n"),
            "{out}"
        );

        let rules = Generator.generate_window_rules(&[WindowRule {
            match_: "class:^foot$".into(),
            float: Some(true),
            ..Default::default()
        }]);
        assert!(
            rules.contains("windowrule = float on, match:class foot\n\n"),
            "{rules}"
        );
    }
}
