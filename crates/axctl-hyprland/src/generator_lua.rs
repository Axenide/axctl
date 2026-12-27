use axctl_ipc::{
    ConfigAppearance, ConfigKeybinds, Keybind, LayerRule, LuaConfigGenerator, WindowRule,
    modifier_self_group,
};

use crate::generator::parse_color_string;
use crate::transport::go_quote;

pub struct LuaGenerator;

fn lua_bool(v: bool) -> &'static str {
    if v { "true" } else { "false" }
}

fn lua_quote(s: &str) -> String {
    go_quote(s)
}

impl LuaConfigGenerator for LuaGenerator {
    fn generate_appearance_lua(&self, config: &ConfigAppearance) -> String {
        let mut b = String::new();
        let needs_general = config.gaps.is_some()
            || config.border.is_some()
            || config.layout.as_deref().is_some_and(|l| !l.is_empty());
        let needs_decoration = (config.border.is_some()
            && config.border.as_ref().unwrap().rounding.is_some())
            || config.opacity.is_some()
            || config.shadow.is_some()
            || config.blur.is_some();

        if needs_general {
            b.push_str("hl.config({\n");
            b.push_str("    general = {\n");
            if let Some(gaps) = &config.gaps {
                if let Some(inner) = gaps.inner {
                    b.push_str(&format!("        gaps_in = {inner},\n"));
                }
                if let Some(outer) = gaps.outer {
                    b.push_str(&format!("        gaps_out = {outer},\n"));
                }
            }
            if let Some(border) = &config.border {
                if let Some(width) = border.width {
                    b.push_str(&format!("        border_size = {width},\n"));
                }
                let has_active = border.active_color.is_some();
                let has_inactive = border.inactive_color.is_some();
                if has_active || has_inactive {
                    b.push_str("        col = {\n");
                    if let Some(active) = &border.active_color {
                        let (colors, angle) = parse_color_string(active);
                        if !colors.is_empty() {
                            if !angle.is_empty() {
                                let angle_num = angle.strip_suffix("deg").unwrap_or(&angle);
                                let quoted: Vec<String> =
                                    colors.split_whitespace().map(|cp| go_quote(cp)).collect();
                                b.push_str(&format!(
                                    "            active_border = {{ colors = {{{}}}, angle = {angle_num} }},\n",
                                    quoted.join(", ")
                                ));
                            } else {
                                b.push_str(&format!("            active_border = \"{colors}\",\n"));
                            }
                        }
                    }
                    if let Some(inactive) = &border.inactive_color {
                        let (colors, _) = parse_color_string(inactive);
                        if !colors.is_empty() {
                            b.push_str(&format!(
                                "            inactive_border = \"{}\",\n",
                                colors.trim_end()
                            ));
                        }
                    }
                    b.push_str("        },\n");
                }
            }
            if let Some(layout) = &config.layout {
                if !layout.is_empty() {
                    b.push_str(&format!("        layout = \"{layout}\",\n"));
                }
            }
            b.push_str("    },\n");
        }

        if needs_decoration {
            if !needs_general {
                b.push_str("hl.config({\n");
            }
            b.push_str("    decoration = {\n");
            if let Some(border) = &config.border {
                if let Some(rounding) = border.rounding {
                    b.push_str(&format!("        rounding = {rounding},\n"));
                }
            }
            if let Some(opacity) = &config.opacity {
                if let Some(active) = opacity.active {
                    b.push_str(&format!("        active_opacity = {active:.2},\n"));
                }
                if let Some(inactive) = opacity.inactive {
                    b.push_str(&format!("        inactive_opacity = {inactive:.2},\n"));
                }
            }
            if let Some(shadow) = &config.shadow {
                if let Some(enabled) = shadow.enabled {
                    b.push_str("        shadow = {\n");
                    b.push_str(&format!("            enabled = {},\n", lua_bool(enabled)));
                    if let Some(size) = shadow.size {
                        b.push_str(&format!("            range = {size},\n"));
                    }
                    if let Some(color) = &shadow.color {
                        let (color_str, _) = parse_color_string(color);
                        if !color_str.is_empty() {
                            b.push_str(&format!("            color = \"{color_str}\",\n"));
                        }
                    }
                    b.push_str("        },\n");
                }
            }
            if let Some(blur) = &config.blur {
                b.push_str("        blur = {\n");
                if let Some(enabled) = blur.enabled {
                    b.push_str(&format!("            enabled = {},\n", lua_bool(enabled)));
                }
                if let Some(size) = blur.size {
                    b.push_str(&format!("            size = {size},\n"));
                }
                if let Some(passes) = blur.passes {
                    b.push_str(&format!("            passes = {passes},\n"));
                }
                b.push_str("        },\n");
            }
            b.push_str("    },\n");
        }

        if needs_general || needs_decoration {
            b.push_str("})\n\n");
        }

        if let Some(animations) = &config.animations {
            if let Some(enabled) = animations.enabled {
                b.push_str("hl.config({\n");
                b.push_str(&format!(
                    "    animations = {{ enabled = {} }},\n",
                    lua_bool(enabled)
                ));
                b.push_str("})\n\n");
                if enabled {
                    b.push_str("hl.curve(\"myBezier\", { type = \"bezier\", points = { {0.4, 0.0}, {0.2, 1.0} } })\n\n");
                    b.push_str("hl.animation({ leaf = \"windows\", enabled = true, speed = 2.5, bezier = \"myBezier\", style = \"popin 80%\" })\n");
                    b.push_str("hl.animation({ leaf = \"border\", enabled = true, speed = 2.5, bezier = \"myBezier\" })\n");
                    b.push_str("hl.animation({ leaf = \"fade\", enabled = true, speed = 2.5, bezier = \"myBezier\" })\n");
                    let workspace_style = animations
                        .workspace_style
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("slidefade 20%");
                    b.push_str(&format!(
                        "hl.animation({{ leaf = \"workspaces\", enabled = true, speed = 2.5, bezier = \"myBezier\", style = {} }})\n",
                        go_quote(workspace_style)
                    ));
                }
            }
        }
        b
    }

    fn generate_keybinds_lua(&self, config: &ConfigKeybinds) -> String {
        let mut b = String::from(
            "-- Generated by axctl LuaGenerator (Keybinds)\n-- Do not edit manually!\n\n",
        );
        fn add_bind(b: &mut String, kb: &Keybind) {
            if !kb.enabled || kb.key.is_empty() {
                return;
            }
            let mods = kb.modifiers.join(" + ");
            let is_mouse = kb.key.to_lowercase().starts_with("mouse:");
            let mut key_str = kb.key.clone();
            if !mods.is_empty() {
                key_str = format!("{mods} + {}", kb.key);
            }
            if is_mouse {
                key_str = format!("{mods} + {}", kb.key);
            }
            let mut lua_flags = bind_flags_to_lua(&kb.flags);
            if modifier_self_group(kb) != "" && !lua_flags.contains("release = true") {
                if !lua_flags.is_empty() {
                    lua_flags.push_str(", ");
                }
                lua_flags.push_str("release = true");
            }
            let dispatcher = kb.dispatcher.as_str();
            let arg = kb.argument.as_str();
            if dispatcher.is_empty() || dispatcher == "exec" {
                if !lua_flags.is_empty() {
                    b.push_str(&format!(
                        "hl.bind({}, hl.dsp.exec_cmd({}), {{ {} }})\n",
                        lua_quote(&key_str),
                        lua_quote(arg),
                        lua_flags
                    ));
                } else {
                    b.push_str(&format!(
                        "hl.bind({}, hl.dsp.exec_cmd({}))\n",
                        lua_quote(&key_str),
                        lua_quote(arg)
                    ));
                }
                return;
            }
            let action_lua = dispatcher_to_lua(dispatcher, arg);
            if is_mouse {
                b.push_str(&format!(
                    "hl.bind({}, {}, {{ mouse = true }})\n",
                    lua_quote(&key_str),
                    action_lua
                ));
            } else if !lua_flags.is_empty() {
                b.push_str(&format!(
                    "hl.bind({}, {}, {{ {} }})\n",
                    lua_quote(&key_str),
                    action_lua,
                    lua_flags
                ));
            } else {
                b.push_str(&format!(
                    "hl.bind({}, {})\n",
                    lua_quote(&key_str),
                    action_lua
                ));
            }
        }

        if let Some(ambxst) = &config.ambxst {
            if let Some(system) = &ambxst.system {
                for kb in system.values() {
                    add_bind(&mut b, kb);
                }
            }
            for kb in ambxst.binds.values() {
                add_bind(&mut b, kb);
            }
        }
        if let Some(custom) = &config.custom {
            for kb in custom {
                add_bind(&mut b, kb);
            }
        }
        b
    }

    fn generate_window_rules_lua(&self, rules: &[WindowRule]) -> String {
        let mut b = String::from(
            "-- Generated by axctl LuaGenerator (Window Rules)\n-- Do not edit manually!\n\n",
        );
        for rule in rules {
            if rule.match_.is_empty() && rule.name.is_empty() {
                continue;
            }
            b.push_str("hl.window_rule({\n");
            if !rule.name.is_empty() {
                b.push_str(&format!("    name = {},\n", lua_quote(&rule.name)));
            }
            if !rule.match_.is_empty() {
                b.push_str(&format!(
                    "    match = {{ class = {} }},\n",
                    lua_quote(&rule.match_)
                ));
            }
            if rule.float == Some(true) {
                b.push_str("    float = true,\n");
            }
            if rule.no_blur == Some(true) {
                b.push_str("    no_blur = true,\n");
            }
            if rule.no_shadow == Some(true) {
                b.push_str("    no_shadow = true,\n");
            }
            if let Some(rounding) = rule.rounding {
                b.push_str(&format!("    rounding = {rounding},\n"));
            }
            if let Some(border_size) = rule.border_size {
                b.push_str(&format!("    border_size = {border_size},\n"));
            }
            if rule.pin == Some(true) {
                b.push_str("    pin = true,\n");
            }
            if rule.fullscreen == Some(true) {
                b.push_str("    fullscreen = true,\n");
            }
            if rule.idle_inhibit == Some(true) {
                b.push_str("    idle_inhibit = \"always\",\n");
            }
            if rule.no_screen_share == Some(true) {
                b.push_str("    no_screen_share = true,\n");
            }
            if let Some(mv) = &rule.move_ {
                if !mv.is_empty() {
                    b.push_str(&format!("    move = {},\n", lua_quote(mv)));
                }
            }
            if let Some(size) = &rule.size {
                if !size.is_empty() {
                    b.push_str(&format!("    size = {},\n", lua_quote(size)));
                }
            }
            if !rule.rule.is_empty() {
                b.push_str(&format!("    -- legacy rule: {}\n", lua_quote(&rule.rule)));
            }
            b.push_str("})\n\n");
        }
        b
    }

    fn generate_layer_rules_lua(&self, rules: &[LayerRule]) -> String {
        let mut b = String::from(
            "-- Generated by axctl LuaGenerator (Layer Rules)\n-- Do not edit manually!\n\n",
        );
        for rule in rules {
            if rule.namespace.is_empty() {
                continue;
            }
            b.push_str("hl.layer_rule({\n");
            if rule.no_anim == Some(true) {
                b.push_str("    no_anim = true,\n");
            }
            if rule.blur == Some(true) {
                b.push_str("    blur = true,\n");
            }
            if rule.blur_popups == Some(true) {
                b.push_str("    blur_popups = true,\n");
            }
            if let Some(value) = rule.ignore_alpha_value {
                b.push_str(&format!("    ignore_alpha = {value:.2},\n"));
            } else if rule.ignore_alpha == Some(true) {
                b.push_str("    ignore_alpha = 0,\n");
            }
            if rule.ignore_zero_alpha == Some(true) {
                b.push_str("    ignore_zero = true,\n");
            }
            if rule.no_shadow == Some(true) {
                b.push_str("    no_shadow = true,\n");
            }
            b.push_str(&format!(
                "    match = {{ namespace = {} }},\n",
                lua_quote(&rule.namespace)
            ));
            b.push_str("})\n\n");
        }
        b
    }

    fn generate_startup_lua(&self, exec: &[String], exec_once: &[String]) -> String {
        if exec.is_empty() && exec_once.is_empty() {
            return String::new();
        }
        let mut b = String::new();
        if !exec_once.is_empty() {
            b.push_str("hl.on(\"hyprland.start\", function()\n");
            for cmd in exec_once {
                if !cmd.trim().is_empty() {
                    b.push_str(&format!("    hl.exec_cmd({})\n", lua_quote(cmd)));
                }
            }
            b.push_str("end)\n\n");
        }
        for cmd in exec {
            if !cmd.trim().is_empty() {
                b.push_str(&format!("hl.exec_cmd({})\n", lua_quote(cmd)));
            }
        }
        b
    }
}

fn bind_flags_to_lua(flags: &str) -> String {
    if flags.is_empty() {
        return String::new();
    }
    let mut parts: Vec<&'static str> = Vec::new();
    for f in flags.chars() {
        match f.to_ascii_lowercase() {
            'l' => parts.push("locked = true"),
            'r' => parts.push("release = true"),
            'n' => parts.push("non_consuming = true"),
            'm' => parts.push("mouse = true"),
            'e' => parts.push("repeating = true"),
            _ => {}
        }
    }
    parts.join(", ")
}

fn is_scrolling_layout_msg(arg: &str) -> bool {
    [
        "focus ",
        "movewindowto ",
        "colresize",
        "promote",
        "togglefit",
        "swapcol ",
        "movecoltoworkspace",
    ]
    .iter()
    .any(|p| arg.starts_with(p))
}

fn is_dwindle_layout_msg(arg: &str) -> bool {
    arg == "rotatesplit" || arg == "togglesplit"
}

fn parse_resize_delta(arg: &str) -> (i64, i64) {
    let mut fields = arg.split_whitespace();
    let dx: i64 = fields.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let dy: i64 = fields.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (dx, dy)
}

fn colresize_fallback(arg: &str) -> Option<i64> {
    let fields: Vec<&str> = arg.split_whitespace().collect();
    if fields.len() < 2 || fields[0] != "colresize" {
        return None;
    }
    let delta = fields[1];
    if delta == "+conf" || delta == "-conf" {
        return None;
    }
    let value: f64 = delta.parse().ok()?;
    if value == 0.0 {
        None
    } else if value > 0.0 {
        Some(50)
    } else {
        Some(-50)
    }
}

fn vertical_scrolling_resize_lua(dy: i64) -> String {
    format!(
        "function()\n\tlocal w = hl.get_active_window()\n\tif w == nil then return end\n\tlocal delta = {dy}\n\tif not w.floating and hl.get_active_workspace().tiled_layout == \"scrolling\" then\n\t\tlocal below = false\n\t\tfor _, o in ipairs(hl.get_workspace_windows(hl.get_active_workspace())) do\n\t\t\tif o ~= w and not o.floating then\n\t\t\t\tlocal overlap = math.min(w.at.x + w.size.x, o.at.x + o.size.x) - math.max(w.at.x, o.at.x)\n\t\t\t\tif overlap > 0 and o.at.y >= w.at.y + w.size.y - 10 then\n\t\t\t\t\tbelow = true\n\t\t\t\t\tbreak\n\t\t\t\tend\n\t\t\tend\n\t\tend\n\t\tif not below then\n\t\t\tdelta = {}\n\t\tend\n\tend\n\thl.dispatch(hl.dsp.window.resize({{ x = 0, y = delta, relative = true }}))\nend",
        -dy
    )
}

fn dispatcher_to_lua(dispatcher: &str, arg: &str) -> String {
    match dispatcher {
        "killactive" => "hl.dsp.window.close()".to_string(),
        "exit" => "hl.dsp.exit()".to_string(),
        "togglefloating" => "hl.dsp.window.float({ action = \"toggle\" })".to_string(),
        "fullscreen" => {
            if arg == "1" {
                "hl.dsp.window.fullscreen({ mode = \"maximized\", action = \"toggle\" })"
                    .to_string()
            } else if arg == "2" {
                "hl.dsp.window.fullscreen_state({ internal = 0, client = 2, action = \"toggle\" })"
                    .to_string()
            } else if arg == "0" {
                "hl.dsp.window.fullscreen({ action = \"unset\" })".to_string()
            } else {
                "hl.dsp.window.fullscreen()".to_string()
            }
        }
        "movefocus" => {
            let cycle = if arg == "d" || arg == "l" {
                "cycleprev"
            } else {
                "cyclenext"
            };
            format!(
                "function() local layout = hl.get_active_workspace().tiled_layout; if layout == \"monocle\" then hl.dispatch(hl.dsp.layout({})) else hl.dispatch(hl.dsp.focus({{ direction = {} }})) end end",
                go_quote(cycle),
                go_quote(arg)
            )
        }
        "movewindow" => {
            if arg.is_empty() {
                return "hl.dsp.window.drag()".to_string();
            }
            let cycle = if arg == "d" || arg == "l" {
                "cycleprev"
            } else {
                "cyclenext"
            };
            format!(
                "function() local layout = hl.get_active_workspace().tiled_layout; if layout == \"monocle\" then hl.dispatch(hl.dsp.layout({})) else hl.dispatch(hl.dsp.window.move({{ direction = {} }})) end end",
                go_quote(cycle),
                go_quote(arg)
            )
        }
        "resizewindow" => {
            if arg.is_empty() {
                "hl.dsp.window.resize()".to_string()
            } else {
                format!("hl.dsp.window.resize({{ {arg} }})")
            }
        }
        "resizeactive" => {
            let (dx, dy) = parse_resize_delta(arg);
            if dx == 0 && dy != 0 {
                return vertical_scrolling_resize_lua(dy);
            }
            format!("hl.dsp.window.resize({{ x = {dx}, y = {dy}, relative = true }})")
        }
        "cyclenext" | "cycleprev" => {
            let next = if dispatcher == "cycleprev" {
                "false"
            } else {
                "true"
            };
            format!("hl.dsp.window.cycle_next({{ next = {next} }})")
        }
        "movetoworkspace" | "movetoworkspacesilent" => {
            format!("hl.dsp.window.move({{ workspace = {} }})", go_quote(arg))
        }
        "workspace" => format!("hl.dsp.focus({{ workspace = {} }})", go_quote(arg)),
        "togglespecialworkspace" => {
            format!("hl.dsp.workspace.toggle_special({})", go_quote(arg))
        }
        "pin" => "hl.dsp.window.pin({ action = \"toggle\" })".to_string(),
        "togglegroup" => "hl.dsp.group.toggle()".to_string(),
        "changegroupactive" => {
            let dir = if arg == "b" || arg == "prev" {
                "prev"
            } else {
                "next"
            };
            format!("hl.dsp.group.{dir}()")
        }
        "focuswindow" => format!("hl.dsp.focus({{ window = {} }})", go_quote(arg)),
        "closewindow" => format!("hl.dsp.window.close({})", go_quote(arg)),
        "dpms" => format!("hl.dsp.dpms({{ action = {} }})", go_quote(arg)),
        "layoutmsg" => {
            if is_scrolling_layout_msg(arg) {
                if let Some(fallback) = colresize_fallback(arg) {
                    return format!(
                        "function() local w = hl.get_active_window(); if w == nil then return end; if w.floating or hl.get_active_workspace().tiled_layout ~= \"scrolling\" then hl.dispatch(hl.dsp.window.resize({{ x = {fallback}, y = 0, relative = true }})) else hl.dispatch(hl.dsp.layout({})) end end",
                        go_quote(arg)
                    );
                }
                return format!(
                    "function() if hl.get_active_workspace().tiled_layout == \"scrolling\" then hl.dispatch(hl.dsp.layout({})) end end",
                    go_quote(arg)
                );
            }
            if is_dwindle_layout_msg(arg) {
                return format!(
                    "function() if hl.get_active_workspace().tiled_layout == \"dwindle\" then hl.dispatch(hl.dsp.layout({})) end end",
                    go_quote(arg)
                );
            }
            format!("hl.dsp.layout({})", go_quote(arg))
        }
        "resizewindowpixel" => format!("hl.dsp.window.resize({{ {arg} }})"),
        "movewindowpixel" => format!("hl.dsp.window.move({{ {arg} }})"),
        "pseudo" => "hl.dsp.window.pseudo()".to_string(),
        "centerwindow" => "hl.dsp.window.center()".to_string(),
        _ => {
            if !arg.is_empty() {
                format!(
                    "hl.dsp.exec_cmd({})",
                    go_quote(&format!("{dispatcher} {arg}"))
                )
            } else {
                format!("hl.dsp.exec_cmd({})", go_quote(dispatcher))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axctl_ipc::{Border, ConfigAppearance, Gaps};

    #[test]
    fn appearance_lua_shape() {
        let config = ConfigAppearance {
            gaps: Some(Gaps {
                inner: Some(2),
                outer: None,
            }),
            border: Some(Border {
                width: Some(2),
                active_color: Some("#aad291".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let out = LuaGenerator.generate_appearance_lua(&config);
        assert!(out.contains("gaps_in = 2,"), "{out}");
        assert!(out.contains("active_border = \"rgba(aad291ff)\""), "{out}");
        assert!(out.starts_with("hl.config({\n"), "{out}");
    }

    #[test]
    fn keybind_and_startup_lua() {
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
        let out = LuaGenerator.generate_keybinds_lua(&config);
        assert!(
            out.contains("hl.bind(\"SUPER + Return\", hl.dsp.exec_cmd(\"foot\"))"),
            "{out}"
        );
        let startup = LuaGenerator.generate_startup_lua(&[], &["waybar".into()]);
        assert!(startup.contains("hl.on(\"hyprland.start\""), "{startup}");
        assert!(startup.contains("hl.exec_cmd(\"waybar\")"), "{startup}");
    }

    #[test]
    fn dispatcher_conversions() {
        assert_eq!(dispatcher_to_lua("killactive", ""), "hl.dsp.window.close()");
        assert_eq!(
            dispatcher_to_lua("fullscreen", "2"),
            "hl.dsp.window.fullscreen_state({ internal = 0, client = 2, action = \"toggle\" })"
        );
        assert_eq!(
            dispatcher_to_lua("resizeactive", "10 -5"),
            "hl.dsp.window.resize({ x = 10, y = -5, relative = true })"
        );
        assert!(dispatcher_to_lua("resizeactive", "0 10").contains("local delta = 10"));
        assert_eq!(bind_flags_to_lua("le"), "locked = true, repeating = true");
    }
}
