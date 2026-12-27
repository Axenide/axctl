//! Color helpers mirroring Go `pkg/ipc/colors.go` (Mango subset).

pub fn mango_color(color_str: &str) -> String {
    let fields: Vec<&str> = color_str.split_whitespace().collect();
    if fields.is_empty() {
        return String::new();
    }
    let mut c = fields[0].to_string();
    let lower = c.to_lowercase();
    for prefix in ["rgba(", "rgb("] {
        if lower.starts_with(prefix) && c.ends_with(')') {
            c = c[prefix.len()..c.len() - 1].to_string();
            break;
        }
    }
    if let Some(stripped) = c.strip_prefix('#') {
        c = stripped.to_string();
    }
    if c.len() >= 2 && c[..2].eq_ignore_ascii_case("0x") {
        c = c[2..].to_string();
    }
    // Mango strictly expects RRGGBBAA (uint32).
    if c.len() == 6 {
        c = format!("{c}ff");
    } else if c.len() == 3 {
        let b = c.as_bytes();
        c = format!(
            "{}{}{}{}{}{}{}{}",
            b[0] as char,
            b[0] as char,
            b[1] as char,
            b[1] as char,
            b[2] as char,
            b[2] as char,
            'f',
            'f'
        );
    } else if c.len() == 4 {
        let b = c.as_bytes();
        c = format!(
            "{}{}{}{}{}{}{}{}",
            b[0] as char,
            b[0] as char,
            b[1] as char,
            b[1] as char,
            b[2] as char,
            b[2] as char,
            b[3] as char,
            b[3] as char
        );
    }
    format!("0x{c}")
}
