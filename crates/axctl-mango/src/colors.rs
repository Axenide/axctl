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
            if let Some(inner) = c.get(prefix.len()..c.len() - 1) {
                c = inner.to_string();
            }
            break;
        }
    }
    if let Some(stripped) = c.strip_prefix('#') {
        c = stripped.to_string();
    }
    let bytes = c.as_bytes();
    if bytes.len() >= 2
        && bytes[0].eq_ignore_ascii_case(&b'0')
        && bytes[1].eq_ignore_ascii_case(&b'x')
    {
        c = c.get(2..).unwrap_or_default().to_string();
    }
    if !c.as_bytes().iter().all(|b| b.is_ascii_hexdigit()) {
        return String::new();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_colors_unchanged() {
        assert_eq!(mango_color("#ff0000"), "0xff0000ff");
        assert_eq!(mango_color("#ff000080"), "0xff000080");
        assert_eq!(mango_color("ff0000"), "0xff0000ff");
        assert_eq!(mango_color("0x123456"), "0x123456ff");
        assert_eq!(mango_color("rgba(ff0000ff)"), "0xff0000ff");
        assert_eq!(mango_color("#abc"), "0xaabbccff");
    }

    #[test]
    fn non_ascii_and_invalid_hex_do_not_panic() {
        assert_eq!(mango_color("#aééé"), "");
        assert_eq!(mango_color("#aé"), "");
        assert_eq!(mango_color("ééé"), "");
        assert_eq!(mango_color("#gggggg"), "");
        assert_eq!(mango_color(""), "");
    }
}
