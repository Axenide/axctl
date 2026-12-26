package main

import (
	"bytes"
	"embed"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"regexp"
	"sort"
	"strconv"
	"strings"
)

//go:embed SKILL.md README.md LICENSE Makefile flake.nix flake.lock go.mod go.sum install.sh *.go docs/*
//go:embed pkg/applications pkg/audio pkg/bluetooth pkg/brightness pkg/clipboard pkg/config pkg/darkmode pkg/icons pkg/idle pkg/keymon pkg/mpris pkg/network pkg/notifications pkg/screenshot pkg/server pkg/tray pkg/transport
//go:embed pkg/ipc/*.go pkg/ipc/hyprland pkg/ipc/mango pkg/ipc/mock pkg/ipc/niri
//go:embed pkg/ipc/wayland/client pkg/ipc/wayland/clipboard pkg/ipc/wayland/ext_idle_notify_v1 pkg/ipc/wayland/extforeigntoplevel pkg/ipc/wayland/extimagecapturesource pkg/ipc/wayland/extimagecopycapture pkg/ipc/wayland/foreign_toplevel_v1 pkg/ipc/wayland/hyprlandexport pkg/ipc/wayland/idle_inhibit_v1 pkg/ipc/wayland/layershell pkg/ipc/wayland/protocols pkg/ipc/wayland/screencopy
var bundledFS embed.FS

const (
	defaultSourceListLimit       = 500
	defaultSourceReadLimit       = 512 * 1024
	defaultSourceEmitLimit       = 64 * 1024
	defaultSourceSearchLimit     = 100
	defaultSourceSnippetLimit    = 240
	defaultSourceSearchFileLimit = 512 * 1024
	sourceTruncatedMarker        = "\n... [truncated] ...\n"
	sourceHelpText               = "Usage: axctl source <list|read|search> [args]\nRead the source bundled in this binary.\n\n  axctl source list [directory]        List bundled files and directories\n  axctl source read <path> [start:end] Print a bundled file or line range\n  axctl source search <regex> [directory]\n                                       Search bundled files by regex\n"
	sourceListHelpText           = "Usage: axctl source list [directory]\nRecursively list bundled files and directories under directory (default: root), sorted by path.\n"
	sourceReadHelpText           = "Usage: axctl source read <path> [start:end]\nPrint a bundled regular file. start:end is an inclusive 1-based line range; either bound may be omitted (:end or start:). The range may also be attached to the path as <path>:<start>:<end>.\n"
	sourceSearchHelpText         = "Usage: axctl source search <regex> [directory]\nSearch bundled files under directory (default: root) line by line for regex and print path:line: text hits.\n"
)

type sourceLimits struct {
	listLimit       int
	readLimit       int64
	emitLimit       int
	searchLimit     int
	snippetLimit    int
	searchFileLimit int64
}

type sourceCommand struct {
	fsys   fs.FS
	limits sourceLimits
}

func (c sourceCommand) withDefaults() sourceCommand {
	if c.fsys == nil {
		c.fsys = bundledFS
	}
	if c.limits.listLimit <= 0 {
		c.limits.listLimit = defaultSourceListLimit
	}
	if c.limits.readLimit <= 0 {
		c.limits.readLimit = defaultSourceReadLimit
	}
	if c.limits.emitLimit <= 0 {
		c.limits.emitLimit = defaultSourceEmitLimit
	}
	if c.limits.searchLimit <= 0 {
		c.limits.searchLimit = defaultSourceSearchLimit
	}
	if c.limits.snippetLimit <= 0 {
		c.limits.snippetLimit = defaultSourceSnippetLimit
	}
	if c.limits.searchFileLimit <= 0 {
		c.limits.searchFileLimit = defaultSourceSearchFileLimit
	}
	return c
}

func runSourceCommand(args []string, stdout, stderr io.Writer) int {
	cmd := sourceCommand{fsys: bundledFS, limits: sourceLimits{
		listLimit:       defaultSourceListLimit,
		readLimit:       defaultSourceReadLimit,
		emitLimit:       defaultSourceEmitLimit,
		searchLimit:     defaultSourceSearchLimit,
		snippetLimit:    defaultSourceSnippetLimit,
		searchFileLimit: defaultSourceSearchFileLimit,
	}}
	return cmd.run(args, stdout, stderr)
}

func isSourceHelpArg(arg string) bool {
	return arg == "--help" || arg == "-h"
}

func (c sourceCommand) run(args []string, stdout, stderr io.Writer) int {
	c = c.withDefaults()
	report := func(status int, format string, values ...any) int {
		fmt.Fprintf(stderr, "axctl source: %s\n", fmt.Sprintf(format, values...))
		return status
	}
	writeHelp := func(text string) int {
		if _, err := io.WriteString(stdout, text); err != nil {
			return report(1, "cannot write output: %v", err)
		}
		return 0
	}
	if len(args) == 0 || (len(args) == 1 && isSourceHelpArg(args[0])) {
		return writeHelp(sourceHelpText)
	}
	switch args[0] {
	case "list":
		return c.runList(args[1:], stdout, stderr)
	case "read":
		return c.runRead(args[1:], stdout, stderr)
	case "search":
		return c.runSearch(args[1:], stdout, stderr)
	default:
		return report(2, "unknown source command %q; see axctl source --help", args[0])
	}
}

func validateSourcePath(path string, allowRoot bool) error {
	if path == "" {
		return errors.New("path must not be empty")
	}
	if strings.ContainsRune(path, '\x00') {
		return errors.New("path must not contain NUL")
	}
	if strings.Contains(path, "\\") {
		return errors.New("path must not contain backslash")
	}
	if path == "." {
		if allowRoot {
			return nil
		}
		return errors.New("path must not be .")
	}
	if !fs.ValidPath(path) {
		return fmt.Errorf("invalid path %q", path)
	}
	return nil
}

func isExcludedSourcePath(path string) bool {
	base := path
	if idx := strings.LastIndex(path, "/"); idx >= 0 {
		base = path[idx+1:]
	}
	return base == "AGENTS.md"
}

func (c sourceCommand) statDirectory(path string, stderr io.Writer) (fs.FileInfo, int) {
	if isExcludedSourcePath(path) {
		fmt.Fprintf(stderr, "axctl source: no such directory %q\n", path)
		return nil, 1
	}
	info, err := fs.Stat(c.fsys, path)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			fmt.Fprintf(stderr, "axctl source: no such directory %q\n", path)
			return nil, 1
		}
		fmt.Fprintf(stderr, "axctl source: cannot stat %q: %v\n", path, err)
		return nil, 1
	}
	if !info.IsDir() {
		fmt.Fprintf(stderr, "axctl source: %q is not a directory\n", path)
		return nil, 2
	}
	return info, 0
}

type sourceListEntry struct {
	path  string
	isDir bool
}

func (c sourceCommand) runList(args []string, stdout, stderr io.Writer) int {
	report := func(status int, format string, values ...any) int {
		fmt.Fprintf(stderr, "axctl source: %s\n", fmt.Sprintf(format, values...))
		return status
	}
	if len(args) == 1 && isSourceHelpArg(args[0]) {
		if _, err := io.WriteString(stdout, sourceListHelpText); err != nil {
			return report(1, "cannot write output: %v", err)
		}
		return 0
	}
	if len(args) > 1 {
		return report(2, "list expected at most one directory; see axctl source list --help")
	}
	dir := "."
	if len(args) == 1 {
		dir = args[0]
	}
	if err := validateSourcePath(dir, true); err != nil {
		return report(2, "invalid path %q", dir)
	}
	if _, status := c.statDirectory(dir, stderr); status != 0 {
		return status
	}
	var entries []sourceListEntry
	err := fs.WalkDir(c.fsys, dir, func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if path == dir {
			return nil
		}
		if isExcludedSourcePath(path) {
			if d.IsDir() {
				return fs.SkipDir
			}
			return nil
		}
		entries = append(entries, sourceListEntry{path: path, isDir: d.IsDir()})
		return nil
	})
	if err != nil {
		return report(1, "cannot list %q: %v", dir, err)
	}
	sort.Slice(entries, func(i, j int) bool { return entries[i].path < entries[j].path })
	truncated := len(entries) > c.limits.listLimit
	if truncated {
		entries = entries[:c.limits.listLimit]
	}
	for _, entry := range entries {
		name := entry.path
		if entry.isDir {
			name += "/"
		}
		if _, err := fmt.Fprintln(stdout, name); err != nil {
			return report(1, "cannot write output: %v", err)
		}
	}
	if truncated {
		fmt.Fprintf(stderr, "axctl source: list truncated at %d entries\n", c.limits.listLimit)
	}
	return 0
}

type sourceLineRange struct {
	start    int
	end      int
	hasStart bool
	hasEnd   bool
}

func parseSourceLineRange(text string) (sourceLineRange, error) {
	idx := strings.Index(text, ":")
	if idx < 0 {
		return sourceLineRange{}, errors.New("expected start:end")
	}
	if strings.Contains(text[idx+1:], ":") {
		return sourceLineRange{}, errors.New("expected start:end")
	}
	parseNum := func(s string) (int, error) {
		if s == "" {
			return 0, errors.New("empty line number")
		}
		for _, r := range s {
			if r < '0' || r > '9' {
				return 0, fmt.Errorf("invalid line number %q", s)
			}
		}
		n, err := strconv.Atoi(s)
		if err != nil {
			return 0, fmt.Errorf("invalid line number %q", s)
		}
		if n < 1 {
			return 0, errors.New("line numbers must be positive")
		}
		return n, nil
	}
	var rng sourceLineRange
	if s := text[:idx]; s != "" {
		n, err := parseNum(s)
		if err != nil {
			return sourceLineRange{}, err
		}
		rng.start = n
		rng.hasStart = true
	}
	if s := text[idx+1:]; s != "" {
		n, err := parseNum(s)
		if err != nil {
			return sourceLineRange{}, err
		}
		rng.end = n
		rng.hasEnd = true
	}
	if rng.hasStart && rng.hasEnd && rng.end < rng.start {
		return sourceLineRange{}, errors.New("end line before start line")
	}
	return rng, nil
}

func splitSourceLines(data []byte) [][]byte {
	if len(data) == 0 {
		return nil
	}
	var lines [][]byte
	for len(data) > 0 {
		idx := bytes.IndexByte(data, '\n')
		if idx < 0 {
			lines = append(lines, data)
			break
		}
		lines = append(lines, data[:idx+1])
		data = data[idx+1:]
	}
	return lines
}

func alignSourceTail(data []byte) []byte {
	if idx := bytes.IndexByte(data, '\n'); idx >= 0 {
		return data[idx+1:]
	}
	return data
}

func (c sourceCommand) readWhole(file fs.File, size int64) (head, tail []byte, abbreviated, hasTail bool, err error) {
	if size <= c.limits.readLimit {
		head, err = io.ReadAll(io.LimitReader(file, c.limits.readLimit))
		return head, nil, false, false, err
	}
	if seeker, ok := file.(io.Seeker); ok {
		headLen := c.limits.readLimit / 2
		tailLen := c.limits.readLimit - headLen
		if _, seekErr := seeker.Seek(0, io.SeekStart); seekErr == nil {
			head, err = io.ReadAll(io.LimitReader(file, headLen))
			if err != nil {
				return nil, nil, false, false, err
			}
			tailStart := size - tailLen
			if tailStart < 0 {
				tailStart = 0
			}
			if _, seekErr := seeker.Seek(tailStart, io.SeekStart); seekErr == nil {
				var rawTail []byte
				rawTail, err = io.ReadAll(io.LimitReader(file, tailLen))
				if err != nil {
					return nil, nil, false, false, err
				}
				return head, alignSourceTail(rawTail), true, true, nil
			}
		}
		if _, seekErr := seeker.Seek(0, io.SeekStart); seekErr != nil {
			return nil, nil, false, false, seekErr
		}
		head, err = io.ReadAll(io.LimitReader(file, c.limits.readLimit))
		return head, nil, true, false, err
	}
	head, err = io.ReadAll(io.LimitReader(file, c.limits.readLimit))
	return head, nil, true, false, err
}

func abbreviateSourceSingle(data []byte, marker []byte, limit int) []byte {
	if limit <= len(marker) {
		return append([]byte(nil), marker[:limit]...)
	}
	avail := limit - len(marker)
	headLen := avail / 2
	tailLen := avail - headLen
	out := make([]byte, 0, limit)
	out = append(out, data[:headLen]...)
	out = append(out, marker...)
	if tailLen > 0 {
		out = append(out, data[len(data)-tailLen:]...)
	}
	return out
}

func abbreviateSourceTwo(head, tail, marker []byte, limit int) []byte {
	if limit <= len(marker) {
		return append([]byte(nil), marker[:limit]...)
	}
	avail := limit - len(marker)
	headLen := avail / 2
	if headLen > len(head) {
		headLen = len(head)
	}
	tailLen := avail - headLen
	if tailLen > len(tail) {
		tailLen = len(tail)
	}
	if extra := avail - headLen - tailLen; extra > 0 {
		add := extra
		if add > len(head)-headLen {
			add = len(head) - headLen
		}
		headLen += add
	}
	out := make([]byte, 0, limit)
	out = append(out, head[:headLen]...)
	out = append(out, marker...)
	if tailLen > 0 {
		out = append(out, tail[len(tail)-tailLen:]...)
	}
	return out
}

func writeSourceReadOutput(stdout io.Writer, head, tail []byte, abbreviated, hasTail bool, emitLimit int) (bool, error) {
	marker := []byte(sourceTruncatedMarker)
	truncated := abbreviated
	var out []byte
	switch {
	case !abbreviated:
		if len(head) <= emitLimit {
			out = head
		} else {
			truncated = true
			out = abbreviateSourceSingle(head, marker, emitLimit)
		}
	case hasTail:
		if len(head)+len(marker)+len(tail) <= emitLimit {
			out = make([]byte, 0, len(head)+len(marker)+len(tail))
			out = append(out, head...)
			out = append(out, marker...)
			out = append(out, tail...)
		} else {
			out = abbreviateSourceTwo(head, tail, marker, emitLimit)
		}
	default:
		if len(head)+len(marker) <= emitLimit {
			out = make([]byte, 0, len(head)+len(marker))
			out = append(out, head...)
			out = append(out, marker...)
		} else if emitLimit > len(marker) {
			out = make([]byte, 0, emitLimit)
			out = append(out, head[:emitLimit-len(marker)]...)
			out = append(out, marker...)
		} else {
			out = append([]byte(nil), marker[:emitLimit]...)
		}
	}
	if len(out) == 0 {
		return truncated, nil
	}
	_, err := stdout.Write(out)
	return truncated, err
}

func (c sourceCommand) runRead(args []string, stdout, stderr io.Writer) int {
	report := func(status int, format string, values ...any) int {
		fmt.Fprintf(stderr, "axctl source: %s\n", fmt.Sprintf(format, values...))
		return status
	}
	if len(args) == 1 && isSourceHelpArg(args[0]) {
		if _, err := io.WriteString(stdout, sourceReadHelpText); err != nil {
			return report(1, "cannot write output: %v", err)
		}
		return 0
	}
	if len(args) < 1 || len(args) > 2 {
		return report(2, "read requires a path and optional range; see axctl source read --help")
	}
	path := args[0]
	var rng sourceLineRange
	if len(args) == 2 {
		parsed, err := parseSourceLineRange(args[1])
		if err != nil {
			return report(2, "invalid range %q: %v", args[1], err)
		}
		rng = parsed
	} else if strings.Count(path, ":") >= 2 {
		idx := strings.Index(path, ":")
		parsed, err := parseSourceLineRange(path[idx+1:])
		if err != nil {
			return report(2, "invalid range %q: %v", path[idx+1:], err)
		}
		path = path[:idx]
		rng = parsed
	}
	if err := validateSourcePath(path, false); err != nil {
		return report(2, "invalid path %q", path)
	}
	if isExcludedSourcePath(path) {
		return report(1, "no such file %q", path)
	}
	info, err := fs.Stat(c.fsys, path)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return report(1, "no such file %q", path)
		}
		return report(1, "cannot stat %q: %v", path, err)
	}
	if info.IsDir() {
		if path == "." {
			return report(2, "%q is a directory; use 'axctl source list'", path)
		}
		return report(2, "%q is a directory; use 'axctl source list %s'", path, path)
	}
	if !info.Mode().IsRegular() {
		return report(2, "%q is not a regular file", path)
	}
	file, err := c.fsys.Open(path)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return report(1, "no such file %q", path)
		}
		return report(1, "cannot read %q: %v", path, err)
	}
	defer file.Close()

	effectiveStart := 1
	if rng.hasStart {
		effectiveStart = rng.start
	}
	whole := effectiveStart == 1 && !rng.hasEnd
	var head, tail []byte
	var abbreviated, hasTail bool
	if whole {
		head, tail, abbreviated, hasTail, err = c.readWhole(file, info.Size())
		if err != nil {
			return report(1, "cannot read %q: %v", path, err)
		}
	} else {
		var data []byte
		data, err = io.ReadAll(io.LimitReader(file, c.limits.readLimit))
		if err != nil {
			return report(1, "cannot read %q: %v", path, err)
		}
		truncatedByLimit := info.Size() > c.limits.readLimit
		lines := splitSourceLines(data)
		if effectiveStart > len(lines) {
			if truncatedByLimit {
				fmt.Fprintf(stderr, "axctl source: read truncated at %d bytes\n", c.limits.readLimit)
			}
			return report(1, "start line %d beyond end of file %q", effectiveStart, path)
		}
		endLine := len(lines)
		if rng.hasEnd && rng.end < endLine {
			endLine = rng.end
		}
		head = bytes.Join(lines[effectiveStart-1:endLine], nil)
		endsWithNewline := len(data) > 0 && data[len(data)-1] == '\n'
		complete := !truncatedByLimit || (rng.hasEnd && (rng.end < len(lines) || (rng.end == len(lines) && endsWithNewline)))
		abbreviated = !complete
	}
	truncated, err := writeSourceReadOutput(stdout, head, tail, abbreviated, hasTail, c.limits.emitLimit)
	if err != nil {
		return report(1, "cannot write output: %v", err)
	}
	if truncated {
		fmt.Fprintf(stderr, "axctl source: read truncated: output abbreviated for %q\n", path)
	}
	return 0
}

type sourceSearchHit struct {
	path string
	line int
	text string
}

func (c sourceCommand) runSearch(args []string, stdout, stderr io.Writer) int {
	report := func(status int, format string, values ...any) int {
		fmt.Fprintf(stderr, "axctl source: %s\n", fmt.Sprintf(format, values...))
		return status
	}
	if len(args) == 1 && isSourceHelpArg(args[0]) {
		if _, err := io.WriteString(stdout, sourceSearchHelpText); err != nil {
			return report(1, "cannot write output: %v", err)
		}
		return 0
	}
	if len(args) < 1 || len(args) > 2 {
		return report(2, "search requires a regex and optional directory; see axctl source search --help")
	}
	pattern := args[0]
	if pattern == "" {
		return report(2, "search requires a non-empty regex; see axctl source search --help")
	}
	re, err := regexp.Compile(pattern)
	if err != nil {
		return report(2, "invalid regex %q: %v", pattern, err)
	}
	dir := "."
	if len(args) == 2 {
		dir = args[1]
	}
	if err := validateSourcePath(dir, true); err != nil {
		return report(2, "invalid path %q", dir)
	}
	if _, status := c.statDirectory(dir, stderr); status != 0 {
		return status
	}
	var hits []sourceSearchHit
	skipped := 0
	walkErr := fs.WalkDir(c.fsys, dir, func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			if path == dir {
				return err
			}
			skipped++
			if d != nil && d.IsDir() {
				return fs.SkipDir
			}
			return nil
		}
		if path == dir || d.IsDir() {
			return nil
		}
		if isExcludedSourcePath(path) {
			return nil
		}
		if !d.Type().IsRegular() {
			skipped++
			return nil
		}
		info, infoErr := d.Info()
		if infoErr != nil {
			skipped++
			return nil
		}
		if info.Size() > c.limits.searchFileLimit {
			skipped++
			return nil
		}
		file, openErr := c.fsys.Open(path)
		if openErr != nil {
			skipped++
			return nil
		}
		data, readErr := io.ReadAll(io.LimitReader(file, c.limits.searchFileLimit+1))
		file.Close()
		if readErr != nil || int64(len(data)) > c.limits.searchFileLimit {
			skipped++
			return nil
		}
		if bytes.Contains(data, []byte{0}) {
			skipped++
			return nil
		}
		for i, raw := range splitSourceLines(data) {
			line := bytes.TrimSuffix(raw, []byte{'\n'})
			if !re.Match(line) {
				continue
			}
			snippet := line
			if len(snippet) > c.limits.snippetLimit {
				snippet = snippet[:c.limits.snippetLimit]
			}
			hits = append(hits, sourceSearchHit{path: path, line: i + 1, text: string(snippet)})
		}
		return nil
	})
	if walkErr != nil {
		return report(1, "cannot search %q: %v", dir, walkErr)
	}
	sort.Slice(hits, func(i, j int) bool {
		if hits[i].path != hits[j].path {
			return hits[i].path < hits[j].path
		}
		return hits[i].line < hits[j].line
	})
	if len(hits) == 0 {
		if skipped > 0 {
			fmt.Fprintf(stderr, "axctl source: skipped %d file(s)\n", skipped)
		}
		return report(1, "no matches for %q", pattern)
	}
	truncated := len(hits) > c.limits.searchLimit
	if truncated {
		hits = hits[:c.limits.searchLimit]
	}
	for _, hit := range hits {
		if _, err := fmt.Fprintf(stdout, "%s:%d: %s\n", hit.path, hit.line, hit.text); err != nil {
			return report(1, "cannot write output: %v", err)
		}
	}
	if skipped > 0 {
		fmt.Fprintf(stderr, "axctl source: skipped %d file(s)\n", skipped)
	}
	if truncated {
		fmt.Fprintf(stderr, "axctl source: search truncated at %d hits\n", c.limits.searchLimit)
	}
	return 0
}
