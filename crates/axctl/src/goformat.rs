fn is_go_printable(c: char) -> bool {
    if c.is_control() {
        return false;
    }
    if c != ' ' && c.is_whitespace() {
        return false;
    }
    let cp = c as u32;
    if matches!(cp, 0x00ad | 0x061c | 0x180e | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2064 | 0x2066..=0x206f | 0xfeff | 0xfff9..=0xfffb)
    {
        return false;
    }
    if (0xe000..=0xf8ff).contains(&cp)
        || (0xf0000..=0xffffd).contains(&cp)
        || (0x100000..=0x10fffd).contains(&cp)
        || (0xfdd0..=0xfdef).contains(&cp)
        || (cp & 0xffff) >= 0xfffe
    {
        return false;
    }
    true
}

/// Go `strconv.Quote` approximation for `%q` formatting in error
/// messages: double-quoted with the usual escapes, non-printable
/// runes escaped as `\x`, `\u` or `\U` like Go. Covers the inputs
/// CLI validation can produce (plain words and paths).
pub fn go_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{07}' => out.push_str("\\a"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\u{0b}' => out.push_str("\\v"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c if !is_go_printable(c) => {
                let cp = c as u32;
                if cp < 0x80 {
                    out.push_str(&format!("\\x{cp:02x}"));
                } else if cp <= 0xffff {
                    out.push_str(&format!("\\u{cp:04x}"));
                } else {
                    out.push_str(&format!("\\U{cp:08x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_plain_and_special() {
        assert_eq!(go_quote("cli.md"), "\"cli.md\"");
        assert_eq!(go_quote("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
    }

    #[test]
    fn quotes_non_printable_unicode() {
        assert_eq!(go_quote("\u{0085}"), "\"\\u0085\"");
        assert_eq!(go_quote("\u{2028}"), "\"\\u2028\"");
        assert_eq!(go_quote("\u{2029}"), "\"\\u2029\"");
        assert_eq!(go_quote("\u{e000}"), "\"\\ue000\"");
        assert_eq!(go_quote("\u{1fffe}"), "\"\\U0001fffe\"");
        assert_eq!(go_quote("\u{07}"), "\"\\a\"");
        assert_eq!(go_quote("héllo"), "\"héllo\"");
    }
}
