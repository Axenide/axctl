use std::io::Write;

use crate::bundled;
use crate::goformat::go_quote;

#[derive(Debug, Clone)]
pub struct DocsTopic {
    pub name: String,
    pub path: String,
}

pub fn bundled_docs_topics() -> Result<Vec<DocsTopic>, String> {
    let mut topics = vec![DocsTopic {
        name: "skill".to_string(),
        path: "crates/axctl/SKILL.md".to_string(),
    }];
    let mut seen = std::collections::HashSet::from(["find".to_string(), "skill".to_string()]);
    for filename in bundled::child_file_names("docs") {
        let Some(stem) = filename.strip_suffix(".md") else {
            continue;
        };
        let mut name = stem.to_lowercase();
        if filename == "README.md" {
            name = "index".to_string();
        }
        if seen.contains(&name) {
            return Err(format!(
                "conflicting documentation topic {}",
                go_quote(&name)
            ));
        }
        seen.insert(name.clone());
        topics.push(DocsTopic {
            name,
            path: format!("docs/{filename}"),
        });
    }
    topics.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(topics)
}

fn report<E: Write>(stderr: &mut E, command: &str, status: i32, message: String) -> i32 {
    let _ = writeln!(stderr, "axctl {command}: {message}");
    status
}

pub fn run_docs_command<O: Write, E: Write>(
    command: &str,
    args: &[String],
    stdout: &mut O,
    stderr: &mut E,
) -> i32 {
    let help = args.len() == 1 && (args[0] == "--help" || args[0] == "-h");
    if command == "skill" {
        if help {
            return match writeln!(stdout, "Usage: axctl skill\nPrint the bundled agent guide.") {
                Ok(()) => 0,
                Err(err) => report(stderr, command, 1, format!("cannot write output: {err}")),
            };
        }
        if !args.is_empty() {
            return report(
                stderr,
                command,
                2,
                "expected no arguments; see axctl skill --help".to_string(),
            );
        }
    }

    let topics = match bundled_docs_topics() {
        Ok(topics) => topics,
        Err(err) => {
            return report(
                stderr,
                command,
                1,
                format!("cannot load documentation: {err}"),
            );
        }
    };

    let mut name = "index".to_string();
    if command == "skill" {
        name = "skill".to_string();
    } else if help {
        let names: Vec<&str> = topics.iter().map(|t| t.name.as_str()).collect();
        return match writeln!(
            stdout,
            "Usage: axctl docs [topic]\n       axctl docs find <query>\n\nTopics: {}",
            names.join(", ")
        ) {
            Ok(()) => 0,
            Err(err) => report(stderr, command, 1, format!("cannot write output: {err}")),
        };
    } else if !args.is_empty() && args[0] == "find" {
        let query = args[1..].join(" ");
        if query.trim().is_empty() {
            return report(
                stderr,
                command,
                2,
                "find requires a nonblank query; see axctl docs --help".to_string(),
            );
        }
        let query_lower = query.to_lowercase();
        let mut found = false;
        for topic in &topics {
            let Some(page) = bundled::lookup(&topic.path) else {
                return report(
                    stderr,
                    command,
                    1,
                    format!(
                        "cannot read topic {}: no such bundled file",
                        go_quote(&topic.name)
                    ),
                );
            };
            let text = String::from_utf8_lossy(page);
            for (i, line) in text.split('\n').enumerate() {
                if line.to_lowercase().contains(&query_lower) {
                    found = true;
                    if writeln!(stdout, "{}:{}: {}", topic.name, i + 1, line).is_err() {
                        return report(
                            stderr,
                            command,
                            1,
                            "cannot write output: broken pipe".to_string(),
                        );
                    }
                }
            }
        }
        if !found {
            return report(
                stderr,
                command,
                1,
                format!("no matches for {}", go_quote(&query)),
            );
        }
        return 0;
    } else if args.len() > 1 {
        return report(
            stderr,
            command,
            2,
            "expected a single topic; see axctl docs --help".to_string(),
        );
    } else if args.len() == 1 {
        name = args[0].clone();
    }

    for topic in &topics {
        if topic.name != name {
            continue;
        }
        let Some(page) = bundled::lookup(&topic.path) else {
            return report(
                stderr,
                command,
                1,
                format!(
                    "cannot read topic {}: no such bundled file",
                    go_quote(&name)
                ),
            );
        };
        return match stdout.write_all(page) {
            Ok(()) => 0,
            Err(err) => report(stderr, command, 1, format!("cannot write output: {err}")),
        };
    }
    report(
        stderr,
        command,
        2,
        format!("unknown topic {}; see axctl docs --help", go_quote(&name)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(command: &str, args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let status = run_docs_command(command, &args, &mut stdout, &mut stderr);
        (
            status,
            String::from_utf8(stdout).unwrap(),
            String::from_utf8(stderr).unwrap(),
        )
    }

    fn canonical(rel: &str) -> Vec<u8> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        std::fs::read(root.join(rel)).unwrap()
    }

    use std::path::PathBuf;

    #[test]
    fn canonical_pages_match_checkout() {
        let topics = bundled_docs_topics().unwrap();
        let check = |path: &str, command: &str, args: &[&str]| {
            let (status, stdout, stderr) = run(command, args);
            assert_eq!(status, 0, "{command} {args:?} stderr={stderr}");
            assert_eq!(stderr, "");
            assert_eq!(stdout.as_bytes(), canonical(path).as_slice(), "{path}");
        };
        check("crates/axctl/SKILL.md", "skill", &[]);
        check("crates/axctl/SKILL.md", "docs", &["skill"]);
        check("docs/README.md", "docs", &[]);
        check("docs/README.md", "docs", &["index"]);
        for topic in &topics {
            check(&topic.path, "docs", &[&topic.name]);
        }
    }

    #[test]
    fn help_lists_topics() {
        let topics = bundled_docs_topics().unwrap();
        let mut names: Vec<&str> = topics.iter().map(|t| t.name.as_str()).collect();
        names.sort();
        for flag in ["--help", "-h"] {
            let (status, stdout, stderr) = run("docs", &[flag]);
            assert_eq!(status, 0);
            assert_eq!(stderr, "");
            assert!(stdout.contains("axctl docs find <query>"), "{stdout}");
            assert!(
                stdout.contains(&format!("Topics: {}\n", names.join(", "))),
                "{stdout}"
            );
            let (status, stdout, stderr) = run("skill", &[flag]);
            assert_eq!(status, 0);
            assert_eq!(stderr, "");
            assert!(stdout.contains("Usage: axctl skill"), "{stdout}");
        }
    }

    #[test]
    fn find_searches_case_insensitively() {
        let topics = bundled_docs_topics().unwrap();
        let mut expected = String::new();
        for topic in &topics {
            let page = String::from_utf8(canonical(&topic.path)).unwrap();
            for (i, line) in page.split('\n').enumerate() {
                if line.to_lowercase().contains("unix socket") {
                    expected.push_str(&format!("{}:{}: {}\n", topic.name, i + 1, line));
                }
            }
        }
        assert!(!expected.is_empty());
        for args in [
            &["find", "uNiX SoCkEt"][..],
            &["find", "uNiX", "SoCkEt"][..],
        ] {
            let (status, stdout, stderr) = run("docs", args);
            assert_eq!(status, 0, "{args:?} {stderr}");
            assert_eq!(stderr, "");
            assert_eq!(stdout, expected);
        }
    }

    #[test]
    fn error_cases_match_go() {
        let cases: &[(&str, &[&str], i32, &str)] = &[
            ("docs", &["find"], 2, "nonblank"),
            ("docs", &["find", " \t "], 2, "nonblank"),
            (
                "docs",
                &["find", "nonexistent axctl search fixture 80e6763b"],
                1,
                "no matches",
            ),
            ("docs", &["unknown"], 2, "unknown topic"),
            ("docs", &["cli.md"], 2, "unknown topic"),
            ("docs", &["../skill.md"], 2, "unknown topic"),
            ("docs", &["index", "extra"], 2, "single topic"),
            ("skill", &["extra"], 2, "no arguments"),
        ];
        for (command, args, status, message) in cases {
            let (got, stdout, stderr) = run(command, args);
            assert_eq!(got, *status, "{command} {args:?}: {stderr}");
            assert_eq!(stdout, "");
            assert!(stderr.contains(message), "{command} {args:?}: {stderr}");
        }
    }

    struct FailingWriter;

    impl Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::from_raw_os_error(32))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn write_failure_reports_status_1() {
        for args in [&[][..], &["--help"][..], &["find", "unix socket"][..]] {
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            let mut stderr = Vec::new();
            let status = run_docs_command("docs", &args, &mut FailingWriter, &mut stderr);
            assert_eq!(status, 1, "{args:?}");
            assert!(
                String::from_utf8(stderr)
                    .unwrap()
                    .contains("cannot write output")
            );
        }
    }
}
