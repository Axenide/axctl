use std::io::Write;
use std::path::PathBuf;

use serde_json::{Map, Value};

use crate::goformat::go_quote;
use crate::json_text::indent_json;
use crate::rpc_client::{capitalize, rpc_call};

pub const MEDIA_USAGE: &str = "Usage: axctl media [--player NAME] [--all] <action> [argument]\n\n  list                       List player names\n  info                       Get player identity and capabilities\n  metadata [KEY]             Get track metadata or one field\n  status                     Get playback status\n  play | pause | play-pause | stop | next | previous\n  position [SECONDS[+|-]]    Get position, or seek absolutely or relatively\n  volume [LEVEL[+|-]]        Get volume, or set an absolute or relative level\n  loop [None|Track|Playlist] Get or set repeat mode\n  shuffle [On|Off|Toggle]    Get or set shuffle\n  open <URI|FILE>             Open media in the player\n\nBy default, use the first matching player that supports the action.\nUse -p/--player to select a name from list, or -a/--all for per-player results.\n";

pub fn run_media_cli<O: Write, E: Write>(args: &[String], stdout: &mut O, stderr: &mut E) -> i32 {
    if args.is_empty() || (args.len() == 1 && (args[0] == "--help" || args[0] == "-h")) {
        let _ = stdout.write_all(MEDIA_USAGE.as_bytes());
        return 0;
    }
    let (method, params) = match parse_media_args(args) {
        Ok(parsed) => parsed,
        Err(err) => {
            let _ = writeln!(stderr, "axctl media: {err} (see axctl media --help)");
            return 2;
        }
    };
    let resp = match rpc_call(&method, Value::Object(params), false) {
        Ok(resp) => resp,
        Err(err) => {
            let _ = writeln!(stderr, "axctl media: {err}");
            return 1;
        }
    };
    if !resp.error.is_empty() {
        let _ = writeln!(stderr, "axctl media: {}", resp.error);
        return 1;
    }
    let raw = resp.result_raw().unwrap_or("null");
    if writeln!(stdout, "{}", indent_json(raw)).is_err() {
        let _ = writeln!(stderr, "axctl media: writing result: broken pipe");
        return 1;
    }
    0
}

pub fn parse_media_args(args: &[String]) -> Result<(String, Map<String, Value>), String> {
    let mut params = Map::new();
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "-p" | "--player" => {
                i += 1;
                if i >= args.len() || args[i].is_empty() || args[i].starts_with('-') {
                    return Err(format!("{arg} requires a player name"));
                }
                params.insert("player".into(), Value::String(args[i].clone()));
            }
            "-a" | "--all" => {
                params.insert("all".into(), Value::Bool(true));
            }
            "--" => {
                positional.extend_from_slice(&args[i + 1..]);
                break;
            }
            _ => {
                if arg.starts_with('-') {
                    return Err(format!("unknown option {}", go_quote(arg)));
                }
                positional.push(arg.clone());
            }
        }
        i += 1;
    }
    if positional.is_empty() {
        return Err("missing action".to_string());
    }
    let action = positional[0].clone();
    let values = &positional[1..];
    match action.as_str() {
        "list" => {
            if !params.is_empty() {
                return Err("list does not take a player selection".to_string());
            }
            if !values.is_empty() {
                return Err("list does not accept an argument".to_string());
            }
        }
        "info" | "status" | "play" | "pause" | "play-pause" | "stop" | "next" | "previous" => {
            if !values.is_empty() {
                return Err(format!("{action} does not accept an argument"));
            }
        }
        "metadata" | "position" | "volume" | "loop" | "shuffle" | "open" => {
            if values.len() > 1 {
                return Err(format!("{action} accepts at most one argument"));
            }
            if action == "open" {
                if values.is_empty() || values[0].is_empty() {
                    return Err("open requires a URI or file".to_string());
                }
                let uri = media_file_uri(&values[0])?;
                params.insert("value".into(), Value::String(uri));
            } else if let Some(value) = values.first() {
                if action == "metadata" {
                    params.insert("key".into(), Value::String(value.clone()));
                } else {
                    params.insert("value".into(), Value::String(value.clone()));
                }
            }
        }
        _ => return Err(format!("unknown action {}", go_quote(&action))),
    }
    Ok((format!("Media.{}", capitalize(&action)), params))
}

fn is_absolute_url(value: &str) -> bool {
    let Some(colon) = value.find(':') else {
        return false;
    };
    let scheme = &value[..colon];
    !scheme.is_empty()
        && scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
        && !value[..colon].contains(['/', '?', '#'])
}

pub fn media_file_uri(value: &str) -> Result<String, String> {
    if is_absolute_url(value) {
        return Ok(value.to_string());
    }
    if value.contains("://") {
        return Err(format!(
            "parse {}: missing protocol scheme",
            go_quote(value)
        ));
    }
    let raw = PathBuf::from(value);
    let abs = if raw.is_absolute() {
        raw
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(raw)
    };
    let cleaned = clean_path(&abs);
    Ok(format!("file://{}", percent_encode_path(&cleaned)))
}

fn clean_path(path: &PathBuf) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        use std::path::Component;
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push("/");
    }
    out
}

fn percent_encode_path(path: &PathBuf) -> String {
    let mut out = String::new();
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'.'
            | b'_'
            | b'~'
            | b'$'
            | b'&'
            | b'+'
            | b','
            | b';'
            | b'='
            | b':'
            | b'@'
            | b'/' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<(String, Map<String, Value>), String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        parse_media_args(&args)
    }

    #[test]
    fn open_file_becomes_file_uri() {
        let (method, params) = parse(&["open", "music #100%.mp3"]).unwrap();
        assert_eq!(method, "Media.Open");
        let cwd = std::env::current_dir().unwrap();
        let expected = format!("file://{}/music%20%23100%25.mp3", cwd.to_string_lossy());
        assert_eq!(params["value"], Value::String(expected));
    }

    #[test]
    fn open_file_uri_keeps_path_literals() {
        let (_, params) = parse(&["open", "$&+,:;=@'()*!.mp3"]).unwrap();
        let cwd = std::env::current_dir().unwrap();
        let expected = format!(
            "file://{}/$&+,:;=@%27%28%29%2A%21.mp3",
            cwd.to_string_lossy()
        );
        assert_eq!(params["value"], Value::String(expected));
    }

    #[test]
    fn open_absolute_url_passes_through() {
        let (_, params) = parse(&["open", "https://example.com/a b.mp3"]).unwrap();
        assert_eq!(
            params["value"],
            Value::String("https://example.com/a b.mp3".into())
        );
    }

    #[test]
    fn info_with_all() {
        let (method, params) = parse(&["info", "--all"]).unwrap();
        assert_eq!(method, "Media.Info");
        assert_eq!(params.len(), 1);
        assert_eq!(params["all"], Value::Bool(true));
    }

    #[test]
    fn parse_errors() {
        for args in [
            &["--player"][..],
            &["open"][..],
            &["pause", "unexpected"][..],
            &["info", "unexpected"][..],
            &["list", "--all"][..],
            &["unknown"][..],
            &["--bogus", "list"][..],
            &[] as &[&str],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn run_status_2_on_parse_error() {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        for args in [
            vec!["--player".to_string()],
            vec!["open".to_string()],
            vec!["list".to_string(), "--all".to_string()],
            vec!["unknown".to_string()],
        ] {
            let status = run_media_cli(&args, &mut stdout, &mut stderr);
            assert_eq!(status, 2, "{args:?}");
            assert!(!stderr.is_empty());
            stdout.clear();
            stderr.clear();
        }
        let status = run_media_cli(&[], &mut stdout, &mut stderr);
        assert_eq!(status, 0);
        assert!(
            String::from_utf8(stdout)
                .unwrap()
                .contains("Usage: axctl media")
        );
    }

    #[test]
    fn player_flag_anywhere_and_double_dash() {
        let (method, params) = parse(&["-p", "demo", "metadata", "mpris:length", "--all"]).unwrap();
        assert_eq!(method, "Media.Metadata");
        assert_eq!(params["player"], Value::String("demo".into()));
        assert_eq!(params["key"], Value::String("mpris:length".into()));
        assert_eq!(params["all"], Value::Bool(true));

        let (method, _) = parse(&["--", "list"]).unwrap();
        assert_eq!(method, "Media.List");
    }
}
