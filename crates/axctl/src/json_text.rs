/// Re-indents compact JSON preserving key order and number formatting,
/// mirroring Go's `json.Indent(dst, src, "", "  ")`.
pub fn indent_json(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len() + bytes.len() / 2);
    let mut depth = 0usize;
    let mut i = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    fn newline_indent(out: &mut Vec<u8>, depth: usize) {
        out.push(b'\n');
        for _ in 0..depth {
            out.extend_from_slice(b"  ");
        }
    }

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            out.push(b);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => {
                in_string = true;
                out.push(b'"');
                i += 1;
            }
            b'{' | b'[' => {
                out.push(b);
                let mut j = i + 1;
                while j < bytes.len() && matches!(bytes[j], b' ' | b'\t' | b'\n' | b'\r') {
                    j += 1;
                }
                let closes = (b == b'{' && j < bytes.len() && bytes[j] == b'}')
                    || (b == b'[' && j < bytes.len() && bytes[j] == b']');
                if !closes {
                    depth += 1;
                    newline_indent(&mut out, depth);
                }
                i += 1;
            }
            b'}' | b']' => {
                let prev = out
                    .iter()
                    .rev()
                    .find(|c| !matches!(c, b' ' | b'\t' | b'\n' | b'\r'));
                let empty = prev == Some(&(if b == b'}' { b'{' } else { b'[' }));
                if !empty && depth > 0 {
                    depth -= 1;
                    newline_indent(&mut out, depth);
                }
                out.push(b);
                i += 1;
            }
            b',' => {
                out.push(b',');
                newline_indent(&mut out, depth);
                i += 1;
            }
            b':' => {
                out.extend_from_slice(b": ");
                i += 1;
                while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
                    i += 1;
                }
            }
            b' ' | b'\t' | b'\n' | b'\r' => {
                i += 1;
            }
            _ => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Splits a top-level JSON array's raw text into its element texts,
/// preserving each element's bytes. Returns an empty vec for non-arrays.
pub fn split_json_array(raw: &str) -> Vec<String> {
    let bytes = raw.as_bytes();
    let mut elements = Vec::new();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'[' {
        return elements;
    }
    i += 1;
    let mut start: Option<usize> = None;
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => {
                if start.is_none() {
                    start = Some(i);
                }
                in_string = true;
            }
            b'{' | b'[' => {
                if start.is_none() {
                    start = Some(i);
                }
                depth += 1;
            }
            b'}' | b']' => {
                if depth == 0 {
                    if let Some(s) = start.take() {
                        elements.push(raw[s..i].trim().to_string());
                    }
                    break;
                }
                depth -= 1;
            }
            b',' if depth == 0 => {
                if let Some(s) = start.take() {
                    elements.push(raw[s..i].trim().to_string());
                }
                i += 1;
                continue;
            }
            b' ' | b'\t' | b'\n' | b'\r' => {
                if depth == 0 && start.is_none() {
                    i += 1;
                    continue;
                }
                if start.is_none() {
                    start = Some(i);
                }
            }
            _ => {
                if start.is_none() {
                    start = Some(i);
                }
            }
        }
        i += 1;
    }
    elements
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indents_like_go() {
        assert_eq!(
            indent_json(r#"{"id":1,"result":{"a":[1,2],"b":{}}}"#),
            "{\n  \"id\": 1,\n  \"result\": {\n    \"a\": [\n      1,\n      2\n    ],\n    \"b\": {}\n  }\n}"
        );
        assert_eq!(indent_json(r#"{"a":1}"#), "{\n  \"a\": 1\n}");
        assert_eq!(indent_json("1.50"), "1.50");
        assert_eq!(indent_json(r#""a{b},c""#), r#""a{b},c""#);
        assert_eq!(indent_json("[]"), "[]");
        assert_eq!(indent_json(r#"{"s":"héllo"}"#), "{\n  \"s\": \"héllo\"\n}");
    }

    #[test]
    fn split_array_elements() {
        assert_eq!(
            split_json_array(r#"[{"a":1},[1,2],"x,y", 42 ]"#),
            vec![r#"{"a":1}"#, "[1,2]", r#""x,y""#, "42"]
        );
        assert!(split_json_array("[]").is_empty());
        assert!(split_json_array("{}").is_empty());
    }
}
