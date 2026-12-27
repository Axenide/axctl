/// Splits a desktop Exec line honoring quotes/backslash escapes,
/// mirroring Go's `splitExec`.
pub fn split_exec(value: &str) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = Vec::new();
    let mut token = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut started = false;
    for r in value.chars() {
        if escaped {
            token.push(r);
            escaped = false;
            started = true;
            continue;
        }
        if quote == Some('\'') {
            if r == '\'' {
                quote = None;
                started = true;
                continue;
            }
            token.push(r);
            started = true;
            continue;
        }
        if r == '\\' {
            escaped = true;
            started = true;
            continue;
        }
        if r == '"' && quote == Some('"') {
            quote = None;
            started = true;
            continue;
        }
        if (r == '"' || r == '\'') && quote.is_none() {
            quote = Some(r);
            started = true;
            continue;
        }
        if (r == ' ' || r == '\t') && quote.is_none() {
            if started {
                args.push(std::mem::take(&mut token));
                started = false;
            }
            continue;
        }
        token.push(r);
        started = true;
    }
    if escaped || quote.is_some() {
        return Err("invalid desktop Exec value: unmatched quote or escape".to_string());
    }
    if started {
        args.push(token);
    }
    Ok(args)
}

/// Expands desktop-entry field codes in an Exec line.
pub fn expand_exec(
    value: &str,
    name: &str,
    path: &str,
    icon: &str,
    uris: &[String],
) -> Result<Vec<String>, String> {
    let args = split_exec(value)?;
    let mut result: Vec<String> = Vec::with_capacity(args.len() + 2);
    for arg in &args {
        match arg.as_str() {
            "%i" => {
                if !icon.is_empty() {
                    result.push("--icon".to_string());
                    result.push(icon.to_string());
                }
                continue;
            }
            "%f" | "%u" => {
                if let Some(first) = uris.first() {
                    result.push(first.clone());
                }
                continue;
            }
            "%F" | "%U" => {
                result.extend(uris.iter().cloned());
                continue;
            }
            _ => {}
        }
        let mut expanded = String::new();
        let mut chars = arg.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '%' {
                expanded.push(ch);
                continue;
            }
            let Some(code) = chars.next() else {
                expanded.push('%');
                break;
            };
            match code {
                'c' => expanded.push_str(name),
                'k' => expanded.push_str(path),
                '%' => expanded.push('%'),
                'f' | 'F' | 'u' | 'U' | 'i' => {}
                other => {
                    return Err(format!("unsupported desktop Exec field code %{other}"));
                }
            }
        }
        if !expanded.is_empty() {
            result.push(expanded);
        }
    }
    Ok(result)
}

/// Wraps a command in `$TERMINAL -e` when the entry needs a terminal.
pub fn terminal_command(command: &[String]) -> Result<Vec<String>, String> {
    let terminal = std::env::var("TERMINAL").unwrap_or_default();
    let terminal = terminal.trim();
    if terminal.is_empty() {
        return Err("application requires a terminal but TERMINAL is not set".to_string());
    }
    let mut args = split_exec(terminal).map_err(|_| "invalid TERMINAL value".to_string())?;
    if args.is_empty() {
        return Err("invalid TERMINAL value".to_string());
    }
    args.push("-e".to_string());
    args.extend(command.iter().cloned());
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_cases() {
        assert_eq!(split_exec("foot -s").unwrap(), vec!["foot", "-s"]);
        assert_eq!(
            split_exec(r#"sh -c "echo 'hi there'""#).unwrap(),
            vec!["sh", "-c", "echo 'hi there'"]
        );
        assert_eq!(split_exec(r"a\ b").unwrap(), vec!["a b"]);
        assert!(split_exec(r#""unterminated"#).is_err());
        assert!(split_exec("trailing\\").is_err());
    }

    #[test]
    fn expand_cases() {
        let uris = vec!["file:///tmp/a".to_string(), "file:///tmp/b".to_string()];
        assert_eq!(
            expand_exec("app %f", "App", "/p/app.desktop", "", &uris).unwrap(),
            vec!["app", "file:///tmp/a"]
        );
        assert_eq!(
            expand_exec("app %F", "App", "/p", "", &uris).unwrap(),
            vec!["app", "file:///tmp/a", "file:///tmp/b"]
        );
        assert_eq!(
            expand_exec("app --name=%c %%", "My App", "/p", "", &[]).unwrap(),
            vec!["app", "--name=My App", "%"]
        );
        assert_eq!(
            expand_exec("app %i", "App", "/p", "icon-name", &[]).unwrap(),
            vec!["app", "--icon", "icon-name"]
        );
        assert!(expand_exec("app %z", "App", "/p", "", &[]).is_err());
    }
}
