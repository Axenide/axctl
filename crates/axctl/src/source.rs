use std::collections::BTreeSet;
use std::io::Write;

use regex::Regex;

use crate::bundled;
use crate::goformat::go_quote;

pub const DEFAULT_SOURCE_LIST_LIMIT: usize = 500;
pub const DEFAULT_SOURCE_READ_LIMIT: usize = 512 * 1024;
pub const DEFAULT_SOURCE_EMIT_LIMIT: usize = 64 * 1024;
pub const DEFAULT_SOURCE_SEARCH_LIMIT: usize = 100;
pub const DEFAULT_SOURCE_SNIPPET_LIMIT: usize = 240;
pub const DEFAULT_SOURCE_SEARCH_FILE_LIMIT: usize = 512 * 1024;
pub const SOURCE_TRUNCATED_MARKER: &[u8] = b"\n... [truncated] ...\n";
pub const SOURCE_HELP_TEXT: &str = "Usage: axctl source <list|read|search> [args]\nRead the source bundled in this binary.\n\n  axctl source list [directory]        List bundled files and directories\n  axctl source read <path> [start:end] Print a bundled file or line range\n  axctl source search <regex> [directory]\n                                       Search bundled files by regex\n";
pub const SOURCE_LIST_HELP_TEXT: &str = "Usage: axctl source list [directory]\nRecursively list bundled files and directories under directory (default: root), sorted by path.\n";
pub const SOURCE_READ_HELP_TEXT: &str = "Usage: axctl source read <path> [start:end]\nPrint a bundled regular file. start:end is an inclusive 1-based line range; either bound may be omitted (:end or start:). The range may also be attached to the path as <path>:<start>:<end>.\n";
pub const SOURCE_SEARCH_HELP_TEXT: &str = "Usage: axctl source search <regex> [directory]\nSearch bundled files under directory (default: root) line by line for regex and print path:line: text hits.\n";

#[derive(Debug, Clone, Copy)]
pub struct SourceLimits {
    pub list_limit: usize,
    pub read_limit: usize,
    pub emit_limit: usize,
    pub search_limit: usize,
    pub snippet_limit: usize,
    pub search_file_limit: usize,
}

impl Default for SourceLimits {
    fn default() -> Self {
        Self {
            list_limit: DEFAULT_SOURCE_LIST_LIMIT,
            read_limit: DEFAULT_SOURCE_READ_LIMIT,
            emit_limit: DEFAULT_SOURCE_EMIT_LIMIT,
            search_limit: DEFAULT_SOURCE_SEARCH_LIMIT,
            snippet_limit: DEFAULT_SOURCE_SNIPPET_LIMIT,
            search_file_limit: DEFAULT_SOURCE_SEARCH_FILE_LIMIT,
        }
    }
}

impl SourceLimits {
    fn with_defaults(&self) -> Self {
        let mut limits = *self;
        if limits.list_limit == 0 {
            limits.list_limit = DEFAULT_SOURCE_LIST_LIMIT;
        }
        if limits.read_limit == 0 {
            limits.read_limit = DEFAULT_SOURCE_READ_LIMIT;
        }
        if limits.emit_limit == 0 {
            limits.emit_limit = DEFAULT_SOURCE_EMIT_LIMIT;
        }
        if limits.search_limit == 0 {
            limits.search_limit = DEFAULT_SOURCE_SEARCH_LIMIT;
        }
        if limits.snippet_limit == 0 {
            limits.snippet_limit = DEFAULT_SOURCE_SNIPPET_LIMIT;
        }
        if limits.search_file_limit == 0 {
            limits.search_file_limit = DEFAULT_SOURCE_SEARCH_FILE_LIMIT;
        }
        limits
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsKind {
    Regular,
    Dir,
    Symlink,
}

#[derive(Debug, Clone)]
pub struct FsEntry {
    pub path: String,
    pub kind: FsKind,
    pub size: usize,
}

impl FsEntry {
    pub fn is_dir(&self) -> bool {
        self.kind == FsKind::Dir
    }
}

/// The filesystem surface the source command needs. Production uses the
/// compile-time bundled snapshot; tests inject an in-memory map, exactly
/// like the Go tests inject `fstest.MapFS`.
pub trait SourceFs {
    fn stat(&self, path: &str) -> Option<FsEntry>;
    fn read_file(&self, path: &str) -> Option<Vec<u8>>;
    /// Every entry strictly under `dir` ("." = everything), any order.
    fn walk(&self, dir: &str) -> Vec<FsEntry>;
}

/// `SourceFs` over the compile-time bundled snapshot.
pub struct BundledSourceFs;

impl SourceFs for BundledSourceFs {
    fn stat(&self, path: &str) -> Option<FsEntry> {
        if let Some(data) = bundled::lookup(path) {
            return Some(FsEntry {
                path: path.to_string(),
                kind: FsKind::Regular,
                size: data.len(),
            });
        }
        if bundled::is_directory(path) {
            return Some(FsEntry {
                path: path.to_string(),
                kind: FsKind::Dir,
                size: 0,
            });
        }
        None
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        bundled::lookup(path).map(|data| data.to_vec())
    }

    fn walk(&self, dir: &str) -> Vec<FsEntry> {
        let mut dirs = BTreeSet::new();
        let mut entries = Vec::new();
        for (path, data) in bundled::files_under(dir) {
            let mut parent = path.rsplit_once('/');
            while let Some((rest, _)) = parent {
                if rest == dir {
                    break;
                }
                if dir != "." && !rest.starts_with(&format!("{dir}/")) {
                    break;
                }
                dirs.insert(rest.to_string());
                parent = rest.rsplit_once('/');
            }
            entries.push(FsEntry {
                path: path.to_string(),
                kind: FsKind::Regular,
                size: data.len(),
            });
        }
        for d in dirs {
            entries.push(FsEntry {
                path: d,
                kind: FsKind::Dir,
                size: 0,
            });
        }
        entries
    }
}

pub struct SourceCommand<F: SourceFs> {
    pub fsys: F,
    pub limits: SourceLimits,
}

impl<F: SourceFs> SourceCommand<F> {
    pub fn new(fsys: F) -> Self {
        Self {
            fsys,
            limits: SourceLimits::default(),
        }
    }

    pub fn with_limits(fsys: F, limits: SourceLimits) -> Self {
        Self { fsys, limits }
    }

    pub fn run<O: Write, E: Write>(&self, args: &[String], stdout: &mut O, stderr: &mut E) -> i32 {
        let cmd = Cmd {
            fsys: &self.fsys,
            limits: self.limits.with_defaults(),
        };
        cmd.run_inner(args, stdout, stderr)
    }
}

// The command logic is written against a reference FS so `run` can apply
// limit defaults without owning a second filesystem.
struct Cmd<'a, F: SourceFs> {
    fsys: &'a F,
    limits: SourceLimits,
}

fn report<E: Write>(stderr: &mut E, status: i32, message: String) -> i32 {
    let _ = writeln!(stderr, "axctl source: {message}");
    status
}

fn write_output<O: Write, E: Write>(stdout: &mut O, stderr: &mut E, text: &str) -> i32 {
    match stdout.write_all(text.as_bytes()) {
        Ok(()) => 0,
        Err(err) => report(stderr, 1, format!("cannot write output: {err}")),
    }
}

fn is_help_arg(arg: &str) -> bool {
    arg == "--help" || arg == "-h"
}

/// Mirrors `fs.ValidPath`: unrooted, slash-separated, no empty, `.` or
/// `..` elements.
fn valid_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.ends_with('/') {
        return false;
    }
    path.split('/')
        .all(|elem| !elem.is_empty() && elem != "." && elem != "..")
}

fn validate_source_path(path: &str, allow_root: bool) -> Result<(), String> {
    if path.is_empty() {
        return Err("path must not be empty".to_string());
    }
    if path.contains('\0') {
        return Err("path must not contain NUL".to_string());
    }
    if path.contains('\\') {
        return Err("path must not contain backslash".to_string());
    }
    if path == "." {
        if allow_root {
            return Ok(());
        }
        return Err("path must not be .".to_string());
    }
    if !valid_path(path) {
        return Err(format!("invalid path {}", go_quote(path)));
    }
    Ok(())
}

fn is_excluded_source_path(path: &str) -> bool {
    path.rsplit('/').next() == Some("AGENTS.md")
}

fn is_excluded_entry(path: &str) -> bool {
    // A directory named AGENTS.md prunes its whole subtree.
    path.split('/').any(|part| part == "AGENTS.md")
}

#[derive(Debug, Clone, Copy, Default)]
struct SourceLineRange {
    start: usize,
    end: usize,
    has_start: bool,
    has_end: bool,
}

fn parse_source_line_range(text: &str) -> Result<SourceLineRange, String> {
    let Some(idx) = text.find(':') else {
        return Err("expected start:end".to_string());
    };
    if text[idx + 1..].contains(':') {
        return Err("expected start:end".to_string());
    }
    let parse_num = |s: &str| -> Result<usize, String> {
        if s.is_empty() {
            return Err("empty line number".to_string());
        }
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("invalid line number {}", go_quote(s)));
        }
        let n: usize = s
            .parse()
            .map_err(|_| format!("invalid line number {}", go_quote(s)))?;
        if n < 1 {
            return Err("line numbers must be positive".to_string());
        }
        Ok(n)
    };
    let mut rng = SourceLineRange::default();
    if !text[..idx].is_empty() {
        rng.start = parse_num(&text[..idx])?;
        rng.has_start = true;
    }
    if !text[idx + 1..].is_empty() {
        rng.end = parse_num(&text[idx + 1..])?;
        rng.has_end = true;
    }
    if rng.has_start && rng.has_end && rng.end < rng.start {
        return Err("end line before start line".to_string());
    }
    Ok(rng)
}

fn split_source_lines(data: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        match rest.iter().position(|&b| b == b'\n') {
            Some(idx) => {
                lines.push(&rest[..idx + 1]);
                rest = &rest[idx + 1..];
            }
            None => {
                lines.push(rest);
                break;
            }
        }
    }
    lines
}

fn align_source_tail(data: &[u8]) -> &[u8] {
    match data.iter().position(|&b| b == b'\n') {
        Some(idx) => &data[idx + 1..],
        None => data,
    }
}

fn abbreviate_source_single(data: &[u8], marker: &[u8], limit: usize) -> Vec<u8> {
    if limit <= marker.len() {
        return marker[..limit].to_vec();
    }
    let avail = limit - marker.len();
    let head_len = avail / 2;
    let tail_len = avail - head_len;
    let mut out = Vec::with_capacity(limit);
    out.extend_from_slice(&data[..head_len]);
    out.extend_from_slice(marker);
    if tail_len > 0 {
        out.extend_from_slice(&data[data.len() - tail_len..]);
    }
    out
}

fn abbreviate_source_two(head: &[u8], tail: &[u8], marker: &[u8], limit: usize) -> Vec<u8> {
    if limit <= marker.len() {
        return marker[..limit].to_vec();
    }
    let avail = limit - marker.len();
    let mut head_len = (avail / 2).min(head.len());
    let mut tail_len = (avail - head_len).min(tail.len());
    if avail > head_len + tail_len {
        let extra = (avail - head_len - tail_len).min(head.len() - head_len);
        head_len += extra;
        tail_len = tail.len().min(avail - head_len);
    }
    let mut out = Vec::with_capacity(limit);
    out.extend_from_slice(&head[..head_len]);
    out.extend_from_slice(marker);
    if tail_len > 0 {
        out.extend_from_slice(&tail[tail.len() - tail_len..]);
    }
    out
}

impl<'a, F: SourceFs> Cmd<'a, F> {
    fn run_inner<O: Write, E: Write>(
        &self,
        args: &[String],
        stdout: &mut O,
        stderr: &mut E,
    ) -> i32 {
        if args.is_empty() || (args.len() == 1 && is_help_arg(&args[0])) {
            return write_output(stdout, stderr, SOURCE_HELP_TEXT);
        }
        match args[0].as_str() {
            "list" => self.run_list(&args[1..], stdout, stderr),
            "read" => self.run_read(&args[1..], stdout, stderr),
            "search" => self.run_search(&args[1..], stdout, stderr),
            other => report(
                stderr,
                2,
                format!(
                    "unknown source command {}; see axctl source --help",
                    go_quote(other)
                ),
            ),
        }
    }

    /// Returns the stat entry or reports the error Go reports and yields
    /// the exit status.
    fn stat_directory<E: Write>(&self, path: &str, stderr: &mut E) -> Result<FsEntry, i32> {
        if is_excluded_source_path(path) {
            let _ = writeln!(stderr, "axctl source: no such directory {}", go_quote(path));
            return Err(1);
        }
        match self.fsys.stat(path) {
            None => {
                let _ = writeln!(stderr, "axctl source: no such directory {}", go_quote(path));
                Err(1)
            }
            Some(info) if !info.is_dir() => {
                let _ = writeln!(
                    stderr,
                    "axctl source: {} is not a directory",
                    go_quote(path)
                );
                Err(2)
            }
            Some(info) => Ok(info),
        }
    }

    fn run_list<O: Write, E: Write>(&self, args: &[String], stdout: &mut O, stderr: &mut E) -> i32 {
        if args.len() == 1 && is_help_arg(&args[0]) {
            return write_output(stdout, stderr, SOURCE_LIST_HELP_TEXT);
        }
        if args.len() > 1 {
            return report(
                stderr,
                2,
                "list expected at most one directory; see axctl source list --help".to_string(),
            );
        }
        let dir = if args.is_empty() { "." } else { &args[0] };
        if validate_source_path(dir, true).is_err() {
            return report(stderr, 2, format!("invalid path {}", go_quote(dir)));
        }
        if let Err(status) = self.stat_directory(dir, stderr) {
            return status;
        }
        let mut entries: Vec<FsEntry> = self
            .fsys
            .walk(dir)
            .into_iter()
            .filter(|e| !is_excluded_entry(&e.path))
            .collect();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        let truncated = entries.len() > self.limits.list_limit;
        entries.truncate(self.limits.list_limit);
        for entry in &entries {
            let name = if entry.is_dir() {
                format!("{}/", entry.path)
            } else {
                entry.path.clone()
            };
            if writeln!(stdout, "{name}").is_err() {
                return report(stderr, 1, "cannot write output: broken pipe".to_string());
            }
        }
        if truncated {
            let _ = writeln!(
                stderr,
                "axctl source: list truncated at {} entries",
                self.limits.list_limit
            );
        }
        0
    }

    fn read_whole(&self, data: &[u8]) -> (Vec<u8>, Vec<u8>, bool, bool) {
        let limit = self.limits.read_limit;
        if data.len() <= limit {
            return (data.to_vec(), Vec::new(), false, false);
        }
        let head_len = limit / 2;
        let tail_len = limit - head_len;
        let head = data[..head_len].to_vec();
        let tail_start = data.len().saturating_sub(tail_len);
        let tail = align_source_tail(&data[tail_start..]).to_vec();
        (head, tail, true, true)
    }

    fn write_read_output<O: Write>(
        &self,
        stdout: &mut O,
        head: &[u8],
        tail: &[u8],
        abbreviated: bool,
        has_tail: bool,
    ) -> Result<bool, std::io::Error> {
        let marker = SOURCE_TRUNCATED_MARKER;
        let emit_limit = self.limits.emit_limit;
        let mut truncated = abbreviated;
        let out: Vec<u8> = if !abbreviated {
            if head.len() <= emit_limit {
                head.to_vec()
            } else {
                truncated = true;
                abbreviate_source_single(head, marker, emit_limit)
            }
        } else if has_tail {
            if head.len() + marker.len() + tail.len() <= emit_limit {
                let mut v = head.to_vec();
                v.extend_from_slice(marker);
                v.extend_from_slice(tail);
                v
            } else {
                abbreviate_source_two(head, tail, marker, emit_limit)
            }
        } else if head.len() + marker.len() <= emit_limit {
            let mut v = head.to_vec();
            v.extend_from_slice(marker);
            v
        } else if emit_limit > marker.len() {
            let mut v = head[..emit_limit - marker.len()].to_vec();
            v.extend_from_slice(marker);
            v
        } else {
            marker[..emit_limit].to_vec()
        };
        if !out.is_empty() {
            stdout.write_all(&out)?;
        }
        Ok(truncated)
    }

    fn run_read<O: Write, E: Write>(&self, args: &[String], stdout: &mut O, stderr: &mut E) -> i32 {
        if args.len() == 1 && is_help_arg(&args[0]) {
            return write_output(stdout, stderr, SOURCE_READ_HELP_TEXT);
        }
        if args.is_empty() || args.len() > 2 {
            return report(
                stderr,
                2,
                "read requires a path and optional range; see axctl source read --help".to_string(),
            );
        }
        let mut path = args[0].clone();
        let mut rng = SourceLineRange::default();
        if args.len() == 2 {
            match parse_source_line_range(&args[1]) {
                Ok(parsed) => rng = parsed,
                Err(err) => {
                    return report(
                        stderr,
                        2,
                        format!("invalid range {}: {err}", go_quote(&args[1])),
                    );
                }
            }
        } else if path.matches(':').count() >= 2 {
            let idx = path.find(':').unwrap();
            match parse_source_line_range(&path[idx + 1..]) {
                Ok(parsed) => rng = parsed,
                Err(err) => {
                    return report(
                        stderr,
                        2,
                        format!("invalid range {}: {err}", go_quote(&path[idx + 1..])),
                    );
                }
            }
            path = path[..idx].to_string();
        }
        if validate_source_path(&path, false).is_err() {
            return report(stderr, 2, format!("invalid path {}", go_quote(&path)));
        }
        if is_excluded_source_path(&path) {
            return report(stderr, 1, format!("no such file {}", go_quote(&path)));
        }
        let Some(info) = self.fsys.stat(&path) else {
            return report(stderr, 1, format!("no such file {}", go_quote(&path)));
        };
        if info.is_dir() {
            if path == "." {
                return report(
                    stderr,
                    2,
                    format!(
                        "{} is a directory; use 'axctl source list'",
                        go_quote(&path)
                    ),
                );
            }
            return report(
                stderr,
                2,
                format!(
                    "{} is a directory; use 'axctl source list {}'",
                    go_quote(&path),
                    path
                ),
            );
        }
        if info.kind != FsKind::Regular {
            return report(
                stderr,
                2,
                format!("{} is not a regular file", go_quote(&path)),
            );
        }
        let Some(data) = self.fsys.read_file(&path) else {
            return report(stderr, 1, format!("cannot read {}", go_quote(&path)));
        };

        let effective_start = if rng.has_start { rng.start } else { 1 };
        let whole = effective_start == 1 && !rng.has_end;
        let (head, tail, abbreviated, has_tail): (Vec<u8>, Vec<u8>, bool, bool);
        if whole {
            let (h, t, a, ht) = self.read_whole(&data);
            head = h;
            tail = t;
            abbreviated = a;
            has_tail = ht;
        } else {
            let limit = self.limits.read_limit;
            let truncated_by_limit = data.len() > limit;
            let slice = &data[..limit.min(data.len())];
            let lines = split_source_lines(slice);
            if effective_start > lines.len() {
                if truncated_by_limit {
                    let _ = writeln!(
                        stderr,
                        "axctl source: read truncated at {} bytes",
                        self.limits.read_limit
                    );
                }
                return report(
                    stderr,
                    1,
                    format!(
                        "start line {effective_start} beyond end of file {}",
                        go_quote(&path)
                    ),
                );
            }
            let mut end_line = lines.len();
            if rng.has_end && rng.end < end_line {
                end_line = rng.end;
            }
            head = lines[effective_start - 1..end_line].concat();
            tail = Vec::new();
            has_tail = false;
            let ends_with_newline = !slice.is_empty() && slice[slice.len() - 1] == b'\n';
            let complete = !truncated_by_limit
                || (rng.has_end
                    && (rng.end < lines.len() || (rng.end == lines.len() && ends_with_newline)));
            abbreviated = !complete;
        }

        match self.write_read_output(stdout, &head, &tail, abbreviated, has_tail) {
            Err(err) => report(stderr, 1, format!("cannot write output: {err}")),
            Ok(truncated) => {
                if truncated {
                    let _ = writeln!(
                        stderr,
                        "axctl source: read truncated: output abbreviated for {}",
                        go_quote(&path)
                    );
                }
                0
            }
        }
    }

    fn run_search<O: Write, E: Write>(
        &self,
        args: &[String],
        stdout: &mut O,
        stderr: &mut E,
    ) -> i32 {
        if args.len() == 1 && is_help_arg(&args[0]) {
            return write_output(stdout, stderr, SOURCE_SEARCH_HELP_TEXT);
        }
        if args.is_empty() || args.len() > 2 {
            return report(
                stderr,
                2,
                "search requires a regex and optional directory; see axctl source search --help"
                    .to_string(),
            );
        }
        let pattern = &args[0];
        if pattern.is_empty() {
            return report(
                stderr,
                2,
                "search requires a non-empty regex; see axctl source search --help".to_string(),
            );
        }
        let re = match Regex::new(pattern) {
            Ok(re) => re,
            Err(err) => {
                return report(
                    stderr,
                    2,
                    format!("invalid regex {}: {err}", go_quote(pattern)),
                );
            }
        };
        let dir = if args.len() == 2 { &args[1] } else { "." };
        if validate_source_path(dir, true).is_err() {
            return report(stderr, 2, format!("invalid path {}", go_quote(dir)));
        }
        if let Err(status) = self.stat_directory(dir, stderr) {
            return status;
        }

        let mut hits: Vec<(String, usize, Vec<u8>)> = Vec::new();
        let mut skipped = 0usize;
        for entry in self.fsys.walk(dir) {
            if entry.is_dir() || is_excluded_entry(&entry.path) {
                continue;
            }
            if entry.kind != FsKind::Regular {
                skipped += 1;
                continue;
            }
            if entry.size > self.limits.search_file_limit {
                skipped += 1;
                continue;
            }
            let Some(data) = self.fsys.read_file(&entry.path) else {
                skipped += 1;
                continue;
            };
            if data.len() > self.limits.search_file_limit || data.contains(&0) {
                skipped += 1;
                continue;
            }
            for (i, raw) in split_source_lines(&data).iter().enumerate() {
                let line = raw.strip_suffix(b"\n").unwrap_or(raw);
                if !re.is_match(&String::from_utf8_lossy(line)) {
                    continue;
                }
                let snippet = &line[..line.len().min(self.limits.snippet_limit)];
                hits.push((entry.path.clone(), i + 1, snippet.to_vec()));
            }
        }
        hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));

        if hits.is_empty() {
            if skipped > 0 {
                let _ = writeln!(stderr, "axctl source: skipped {skipped} file(s)");
            }
            return report(stderr, 1, format!("no matches for {}", go_quote(pattern)));
        }
        let truncated = hits.len() > self.limits.search_limit;
        hits.truncate(self.limits.search_limit);
        for (path, line_no, text) in &hits {
            if writeln!(
                stdout,
                "{}:{}: {}",
                path,
                line_no,
                String::from_utf8_lossy(text)
            )
            .is_err()
            {
                return report(stderr, 1, "cannot write output: broken pipe".to_string());
            }
        }
        if skipped > 0 {
            let _ = writeln!(stderr, "axctl source: skipped {skipped} file(s)");
        }
        if truncated {
            let _ = writeln!(
                stderr,
                "axctl source: search truncated at {} hits",
                self.limits.search_limit
            );
        }
        0
    }
}

pub fn run_source_command<O: Write, E: Write>(
    args: &[String],
    stdout: &mut O,
    stderr: &mut E,
) -> i32 {
    SourceCommand::new(BundledSourceFs).run(args, stdout, stderr)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct MapFs {
        entries: Vec<FsEntry>,
        data: HashMap<String, Vec<u8>>,
    }

    impl MapFs {
        fn new(files: &[(&str, &[u8], FsKind)]) -> Self {
            let mut entries = Vec::new();
            let mut data = HashMap::new();
            let mut dirs = BTreeSet::new();
            for (path, contents, kind) in files {
                entries.push(FsEntry {
                    path: path.to_string(),
                    kind: *kind,
                    size: contents.len(),
                });
                data.insert(path.to_string(), contents.to_vec());
                let mut parent = path.rsplit_once('/');
                while let Some((rest, _)) = parent {
                    dirs.insert(rest.to_string());
                    parent = rest.rsplit_once('/');
                }
            }
            for dir in dirs {
                entries.push(FsEntry {
                    path: dir,
                    kind: FsKind::Dir,
                    size: 0,
                });
            }
            Self { entries, data }
        }

        fn files(list: &[(&str, &[u8])]) -> Self {
            let owned: Vec<(&str, &[u8], FsKind)> = list
                .iter()
                .map(|(p, d)| (*p, *d, FsKind::Regular))
                .collect();
            Self::new(&owned)
        }
    }

    impl SourceFs for MapFs {
        fn stat(&self, path: &str) -> Option<FsEntry> {
            if path == "." {
                return Some(FsEntry {
                    path: ".".to_string(),
                    kind: FsKind::Dir,
                    size: 0,
                });
            }
            self.entries.iter().find(|e| e.path == path).cloned()
        }

        fn read_file(&self, path: &str) -> Option<Vec<u8>> {
            self.data.get(path).cloned()
        }

        fn walk(&self, dir: &str) -> Vec<FsEntry> {
            self.entries
                .iter()
                .filter(|e| dir == "." || e.path.starts_with(&format!("{dir}/")))
                .cloned()
                .collect()
        }
    }

    fn run<F: SourceFs>(cmd: &SourceCommand<F>, args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let status = cmd.run(&args, &mut stdout, &mut stderr);
        (
            status,
            String::from_utf8(stdout).unwrap(),
            String::from_utf8(stderr).unwrap(),
        )
    }

    fn run_prod(args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let status = run_source_command(&args, &mut stdout, &mut stderr);
        (
            status,
            String::from_utf8(stdout).unwrap(),
            String::from_utf8(stderr).unwrap(),
        )
    }

    #[test]
    fn help_texts() {
        for args in [&[][..], &["--help"][..], &["-h"][..]] {
            let (status, stdout, stderr) = run_prod(args);
            assert_eq!(status, 0, "{args:?} {stderr}");
            assert_eq!(stderr, "");
            assert!(stdout.contains("Usage: axctl source"));
            assert!(stdout.contains("axctl source list"));
            assert!(stdout.contains("axctl source read"));
            assert!(stdout.contains("axctl source search"));
        }
        for (args, want) in [
            (
                &["list", "--help"][..],
                "Usage: axctl source list [directory]",
            ),
            (&["list", "-h"][..], "Usage: axctl source list [directory]"),
            (
                &["read", "--help"][..],
                "Usage: axctl source read <path> [start:end]",
            ),
            (
                &["search", "--help"][..],
                "Usage: axctl source search <regex> [directory]",
            ),
        ] {
            let (status, stdout, stderr) = run_prod(args);
            assert_eq!(status, 0, "{args:?} {stderr}");
            assert_eq!(stderr, "");
            assert!(stdout.contains(want), "{args:?} stdout={stdout}");
        }
        let (status, stdout, _) = run_prod(&["read", "--help"]);
        assert_eq!(status, 0);
        assert!(stdout.contains(":end") && stdout.contains("start:"));
        let (status, stdout, stderr) = run_prod(&["frobnicate"]);
        assert_eq!(status, 2);
        assert_eq!(stdout, "");
        assert!(stderr.contains("unknown source command"), "{stderr}");
    }

    #[test]
    fn list_cases() {
        let cmd = SourceCommand::new(MapFs::files(&[
            ("b.txt", b"b\n"),
            ("a.txt", b"a\n"),
            ("dir/x.txt", b"x\n"),
            ("dir/sub/y.txt", b"y\n"),
            ("z.go", b"package z\n"),
        ]));
        let want_root = "a.txt\nb.txt\ndir/\ndir/sub/\ndir/sub/y.txt\ndir/x.txt\nz.go\n";
        for args in [&["list"][..], &["list", "."][..]] {
            let (status, stdout, stderr) = run(&cmd, args);
            assert_eq!(status, 0, "{args:?} {stderr}");
            assert_eq!(stderr, "");
            assert_eq!(stdout, want_root);
        }
        let (status, stdout, stderr) = run(&cmd, &["list", "dir"]);
        assert_eq!(status, 0, "{stderr}");
        assert_eq!(stdout, "dir/sub/\ndir/sub/y.txt\ndir/x.txt\n");

        let capped = SourceCommand::with_limits(
            MapFs::files(&[
                ("b.txt", b"b\n"),
                ("a.txt", b"a\n"),
                ("dir/x.txt", b"x\n"),
                ("dir/sub/y.txt", b"y\n"),
                ("z.go", b"package z\n"),
            ]),
            SourceLimits {
                list_limit: 3,
                ..SourceLimits::default()
            },
        );
        let (status, stdout, stderr) = run(&capped, &["list"]);
        assert_eq!(status, 0);
        assert_eq!(stdout, "a.txt\nb.txt\ndir/\n");
        assert!(stderr.contains("truncated at 3"), "{stderr}");

        let empty = SourceCommand::new(MapFs::new(&[("empty", b"", FsKind::Dir)]));
        let (status, stdout, stderr) = run(&empty, &["list", "empty"]);
        assert_eq!((status, stdout.as_str(), stderr.as_str()), (0, "", ""));
    }

    fn read_fs() -> MapFs {
        MapFs::files(&[
            ("a.txt", b"one\ntwo\nthree\nfour\nfive\n"),
            ("nonl.txt", b"one\ntwo"),
            ("empty.txt", b""),
            ("dir/b.txt", b"b\n"),
        ])
    }

    #[test]
    fn read_ranges() {
        let cmd = SourceCommand::new(read_fs());
        let full = "one\ntwo\nthree\nfour\nfive\n";
        for (args, want) in [
            (&["read", "a.txt"][..], full),
            (&["read", "a.txt", "2:3"][..], "two\nthree\n"),
            (&["read", "a.txt", ":2"][..], "one\ntwo\n"),
            (&["read", "a.txt", "4:"][..], "four\nfive\n"),
            (&["read", "a.txt", "2:99"][..], "two\nthree\nfour\nfive\n"),
            (&["read", "a.txt", ":"][..], full),
            (&["read", "a.txt", "1:1"][..], "one\n"),
            (&["read", "a.txt:2:3"][..], "two\nthree\n"),
            (&["read", "a.txt:4:"][..], "four\nfive\n"),
            (&["read", "a.txt::2"][..], "one\ntwo\n"),
            (&["read", "nonl.txt", "2:2"][..], "two"),
            (&["read", "empty.txt"][..], ""),
        ] {
            let (status, stdout, stderr) = run(&cmd, args);
            assert_eq!(status, 0, "{args:?} {stderr}");
            assert_eq!(stderr, "", "{args:?}");
            assert_eq!(stdout, want, "{args:?}");
        }
    }

    #[test]
    fn read_errors() {
        let cmd = SourceCommand::new(read_fs());
        for (args, status, message) in [
            (&["read"][..], 2, "requires a path"),
            (&["read", "a.txt", "1:2", "extra"][..], 2, "requires a path"),
            (&["read", "a.txt", "0:1"][..], 2, "invalid range"),
            (&["read", "a.txt", "3:2"][..], 2, "invalid range"),
            (&["read", "a.txt", "a:b"][..], 2, "invalid range"),
            (&["read", "a.txt", "1"][..], 2, "invalid range"),
            (&["read", "a.txt", "1:2:3"][..], 2, "invalid range"),
            (&["read", "a.txt", "-1:2"][..], 2, "invalid range"),
            (&["read", "a.txt", ""][..], 2, "invalid range"),
            (&["read", "a.txt:0:1"][..], 2, "invalid range"),
            (&["read", "a.txt", "6:"][..], 1, "beyond end of file"),
            (&["read", "a.txt", "99:100"][..], 1, "beyond end of file"),
            (&["read", "a.txt:6:"][..], 1, "beyond end of file"),
            (&["read", "."][..], 2, "invalid path"),
            (&["read", "dir"][..], 2, "source list"),
            (&["read", "missing.txt"][..], 1, "no such file"),
        ] {
            let (got, stdout, stderr) = run(&cmd, args);
            assert_eq!(got, status, "{args:?} stdout={stdout} stderr={stderr}");
            assert_eq!(stdout, "", "{args:?}");
            assert!(stderr.contains(message), "{args:?} stderr={stderr}");
        }
    }

    #[test]
    fn read_truncation() {
        let data: Vec<u8> = b"0123456789\n".repeat(20);
        let mk = || MapFs::files(&[("big.txt", &data)]);

        let emit = SourceCommand::with_limits(
            mk(),
            SourceLimits {
                emit_limit: 64,
                ..SourceLimits::default()
            },
        );
        let (status, stdout, stderr) = run(&emit, &["read", "big.txt"]);
        assert_eq!(status, 0, "{stderr}");
        assert!(stdout.len() <= 64, "{}", stdout.len());
        assert!(stdout.contains("... [truncated] ..."), "{stdout}");
        assert!(stderr.contains("truncated"), "{stderr}");
        assert!(stdout.starts_with("0123"));
        assert!(stdout.ends_with("0123456789\n"));

        let seek = SourceCommand::with_limits(
            mk(),
            SourceLimits {
                read_limit: 44,
                emit_limit: 1024,
                ..SourceLimits::default()
            },
        );
        let (status, stdout, stderr) = run(&seek, &["read", "big.txt"]);
        assert_eq!(status, 0, "{stderr}");
        assert!(stdout.contains("... [truncated] ..."), "{stdout}");
        assert!(stderr.contains("truncated"), "{stderr}");
        assert!(stdout.starts_with(std::str::from_utf8(&data[..22]).unwrap()));
        assert!(stdout.ends_with("0123456789\n"));

        let range = SourceCommand::with_limits(
            mk(),
            SourceLimits {
                emit_limit: 64,
                ..SourceLimits::default()
            },
        );
        let (status, stdout, stderr) = run(&range, &["read", "big.txt", "2:19"]);
        assert_eq!(status, 0, "{stderr}");
        assert!(stdout.len() <= 64);
        assert!(stdout.contains("... [truncated] ..."), "{stdout}");
        assert!(stdout.ends_with("0123456789\n"));
    }

    #[test]
    fn search_cases() {
        let big: Vec<u8> = b"needle\n".repeat(20);
        let fs = MapFs::new(&[
            ("a.txt", b"one\nneedle two\nthree\n", FsKind::Regular),
            ("dir/b.txt", b"needle alpha\nno\n", FsKind::Regular),
            ("dir/c.txt", b"nothing\n", FsKind::Regular),
            ("bin.dat", b"needle\0in binary\n", FsKind::Regular),
            ("big.txt", &big, FsKind::Regular),
            ("link.txt", b"needle\n", FsKind::Symlink),
        ]);
        let cmd = SourceCommand::with_limits(
            fs,
            SourceLimits {
                search_file_limit: 50,
                ..SourceLimits::default()
            },
        );

        let (status, stdout, stderr) = run(&cmd, &["search", "needle"]);
        assert_eq!(status, 0, "{stderr}");
        assert_eq!(stdout, "a.txt:2: needle two\ndir/b.txt:1: needle alpha\n");
        assert!(stderr.contains("skipped 3 file(s)"), "{stderr}");

        let (status, stdout, stderr) = run(&cmd, &["search", "needle", "dir"]);
        assert_eq!(status, 0, "{stderr}");
        assert_eq!(stdout, "dir/b.txt:1: needle alpha\n");
        assert_eq!(stderr, "");

        let (status, stdout, stderr) = run(&cmd, &["search", "needle|three"]);
        assert_eq!(status, 0, "{stderr}");
        assert_eq!(
            stdout,
            "a.txt:2: needle two\na.txt:3: three\ndir/b.txt:1: needle alpha\n"
        );

        let (status, stdout, stderr) = run(&cmd, &["search", "absent-xyz"]);
        assert_eq!(status, 1);
        assert_eq!(stdout, "");
        assert!(stderr.contains("no matches"), "{stderr}");
        assert!(stderr.contains("skipped 3 file(s)"), "{stderr}");
    }

    #[test]
    fn prod_bundled_source_smoke() {
        let (status, stdout, stderr) = run_prod(&["list", "docs"]);
        assert_eq!(status, 0, "{stderr}");
        assert!(stdout.contains("docs/README.md\n"), "{stdout}");
        assert!(!stdout.contains("AGENTS.md"), "{stdout}");
        let (status, stdout, stderr) = run_prod(&["read", "docs/cli.md"]);
        assert_eq!(status, 0, "{stderr}");
        assert_eq!(stdout.as_bytes(), bundled::lookup("docs/cli.md").unwrap());
    }
}
