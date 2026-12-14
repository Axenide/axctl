package main

import (
	"bytes"
	"errors"
	"io"
	"io/fs"
	"os"
	"strings"
	"testing"
	"testing/fstest"
)

func runSourceForTest(cmd sourceCommand, args ...string) (int, string, string) {
	var stdout, stderr bytes.Buffer
	status := cmd.run(args, &stdout, &stderr)
	return status, stdout.String(), stderr.String()
}

func runProdSourceForTest(args ...string) (int, string, string) {
	var stdout, stderr bytes.Buffer
	status := runSourceCommand(args, &stdout, &stderr)
	return status, stdout.String(), stderr.String()
}

type failingOpenFS struct {
	inner    fs.FS
	failPath string
}

func (f failingOpenFS) Open(name string) (fs.File, error) {
	if name == f.failPath {
		return nil, errors.New("permission denied")
	}
	return f.inner.Open(name)
}

func TestSourceCommandsHelp(t *testing.T) {
	for _, args := range [][]string{nil, {"--help"}, {"-h"}} {
		status, stdout, stderr := runProdSourceForTest(args...)
		if status != 0 || stderr != "" || !strings.Contains(stdout, "Usage: axctl source") || !strings.Contains(stdout, "axctl source list") || !strings.Contains(stdout, "axctl source read") || !strings.Contains(stdout, "axctl source search") {
			t.Fatalf("source %v: status=%d, stdout=%q, stderr=%q", args, status, stdout, stderr)
		}
	}
	for _, tc := range []struct {
		args []string
		want string
	}{
		{[]string{"list", "--help"}, "Usage: axctl source list [directory]"},
		{[]string{"list", "-h"}, "Usage: axctl source list [directory]"},
		{[]string{"read", "--help"}, "Usage: axctl source read <path> [start:end]"},
		{[]string{"search", "--help"}, "Usage: axctl source search <regex> [directory]"},
	} {
		status, stdout, stderr := runProdSourceForTest(tc.args...)
		if status != 0 || stderr != "" || !strings.Contains(stdout, tc.want) {
			t.Fatalf("source %v: status=%d, stdout=%q, stderr=%q", tc.args, status, stdout, stderr)
		}
	}
	status, stdout, stderr := runProdSourceForTest("read", "--help")
	if status != 0 || !strings.Contains(stdout, ":end") || !strings.Contains(stdout, "start:") {
		t.Fatalf("read help range forms: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}
	status, stdout, stderr = runProdSourceForTest("frobnicate")
	if status != 2 || stdout != "" || !strings.Contains(stderr, "unknown source command") {
		t.Fatalf("unknown subcommand: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}
}

func TestSourceCommandsList(t *testing.T) {
	fsys := fstest.MapFS{
		"b.txt":         {Data: []byte("b\n")},
		"a.txt":         {Data: []byte("a\n")},
		"dir/x.txt":     {Data: []byte("x\n")},
		"dir/sub/y.txt": {Data: []byte("y\n")},
		"z.go":          {Data: []byte("package z\n")},
	}
	cmd := sourceCommand{fsys: fsys}
	wantRoot := "a.txt\nb.txt\ndir/\ndir/sub/\ndir/sub/y.txt\ndir/x.txt\nz.go\n"
	for _, args := range [][]string{{"list"}, {"list", "."}} {
		status, stdout, stderr := runSourceForTest(cmd, args...)
		if status != 0 || stderr != "" || stdout != wantRoot {
			t.Fatalf("source %v: status=%d, stdout=%q, stderr=%q; want %q", args, status, stdout, stderr, wantRoot)
		}
	}
	status, stdout, stderr := runSourceForTest(cmd, "list", "dir")
	wantDir := "dir/sub/\ndir/sub/y.txt\ndir/x.txt\n"
	if status != 0 || stderr != "" || stdout != wantDir {
		t.Fatalf("list dir: status=%d, stdout=%q, stderr=%q; want %q", status, stdout, stderr, wantDir)
	}

	capped := sourceCommand{fsys: fsys, limits: sourceLimits{listLimit: 3}}
	status, stdout, stderr = runSourceForTest(capped, "list")
	if status != 0 || stdout != "a.txt\nb.txt\ndir/\n" || !strings.Contains(stderr, "truncated at 3") {
		t.Fatalf("list cap: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}

	emptyCmd := sourceCommand{fsys: fstest.MapFS{"empty": {Mode: fs.ModeDir}}}
	status, stdout, stderr = runSourceForTest(emptyCmd, "list", "empty")
	if status != 0 || stdout != "" || stderr != "" {
		t.Fatalf("list empty: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}
}

func TestSourceCommandsReadRanges(t *testing.T) {
	fsys := fstest.MapFS{
		"a.txt":     {Data: []byte("one\ntwo\nthree\nfour\nfive\n")},
		"nonl.txt":  {Data: []byte("one\ntwo")},
		"empty.txt": {Data: []byte{}},
		"dir/b.txt": {Data: []byte("b\n")},
	}
	cmd := sourceCommand{fsys: fsys}
	full := "one\ntwo\nthree\nfour\nfive\n"
	for _, tc := range []struct {
		args []string
		want string
	}{
		{[]string{"read", "a.txt"}, full},
		{[]string{"read", "a.txt", "2:3"}, "two\nthree\n"},
		{[]string{"read", "a.txt", ":2"}, "one\ntwo\n"},
		{[]string{"read", "a.txt", "4:"}, "four\nfive\n"},
		{[]string{"read", "a.txt", "2:99"}, "two\nthree\nfour\nfive\n"},
		{[]string{"read", "a.txt", ":"}, full},
		{[]string{"read", "a.txt", "1:1"}, "one\n"},
		{[]string{"read", "a.txt:2:3"}, "two\nthree\n"},
		{[]string{"read", "a.txt:4:"}, "four\nfive\n"},
		{[]string{"read", "a.txt::2"}, "one\ntwo\n"},
		{[]string{"read", "nonl.txt", "2:2"}, "two"},
		{[]string{"read", "empty.txt"}, ""},
	} {
		status, stdout, stderr := runSourceForTest(cmd, tc.args...)
		if status != 0 || stderr != "" || stdout != tc.want {
			t.Errorf("source %v: status=%d, stdout=%q, stderr=%q; want stdout=%q", tc.args, status, stdout, stderr, tc.want)
		}
	}
	for _, tc := range []struct {
		args    []string
		status  int
		message string
	}{
		{[]string{"read"}, 2, "requires a path"},
		{[]string{"read", "a.txt", "1:2", "extra"}, 2, "requires a path"},
		{[]string{"read", "a.txt", "0:1"}, 2, "invalid range"},
		{[]string{"read", "a.txt", "3:2"}, 2, "invalid range"},
		{[]string{"read", "a.txt", "a:b"}, 2, "invalid range"},
		{[]string{"read", "a.txt", "1"}, 2, "invalid range"},
		{[]string{"read", "a.txt", "1:2:3"}, 2, "invalid range"},
		{[]string{"read", "a.txt", "-1:2"}, 2, "invalid range"},
		{[]string{"read", "a.txt", ""}, 2, "invalid range"},
		{[]string{"read", "a.txt:0:1"}, 2, "invalid range"},
		{[]string{"read", "a.txt", "6:"}, 1, "beyond end of file"},
		{[]string{"read", "a.txt", "99:100"}, 1, "beyond end of file"},
		{[]string{"read", "a.txt:6:"}, 1, "beyond end of file"},
		{[]string{"read", "."}, 2, "invalid path"},
		{[]string{"read", "dir"}, 2, "source list"},
		{[]string{"read", "missing.txt"}, 1, "no such file"},
	} {
		status, stdout, stderr := runSourceForTest(cmd, tc.args...)
		if status != tc.status || stdout != "" || !strings.Contains(stderr, tc.message) {
			t.Errorf("source %v: status=%d, stdout=%q, stderr=%q; want status=%d message %q", tc.args, status, stdout, stderr, tc.status, tc.message)
		}
	}
}

func TestSourceCommandsReadTruncation(t *testing.T) {
	data := strings.Repeat("0123456789\n", 20)
	mkFS := func() fstest.MapFS {
		return fstest.MapFS{"big.txt": {Data: []byte(data)}}
	}

	emitCmd := sourceCommand{fsys: mkFS(), limits: sourceLimits{emitLimit: 64}}
	status, stdout, stderr := runSourceForTest(emitCmd, "read", "big.txt")
	if status != 0 || len(stdout) > 64 || !strings.Contains(stdout, "... [truncated] ...") || !strings.Contains(stderr, "truncated") || !strings.HasPrefix(stdout, "0123") || !strings.HasSuffix(stdout, "0123456789\n") {
		t.Fatalf("emit truncation: status=%d len=%d stdout=%q stderr=%q", status, len(stdout), stdout, stderr)
	}

	seekCmd := sourceCommand{fsys: mkFS(), limits: sourceLimits{readLimit: 44, emitLimit: 1024}}
	status, stdout, stderr = runSourceForTest(seekCmd, "read", "big.txt")
	if status != 0 || !strings.Contains(stdout, "... [truncated] ...") || !strings.Contains(stderr, "truncated") || !strings.HasPrefix(stdout, data[:22]) || !strings.HasSuffix(stdout, "0123456789\n") {
		t.Fatalf("read-limit head/tail: status=%d stdout=%q stderr=%q", status, stdout, stderr)
	}

	rangeCmd := sourceCommand{fsys: mkFS(), limits: sourceLimits{emitLimit: 64}}
	status, stdout, stderr = runSourceForTest(rangeCmd, "read", "big.txt", "2:19")
	if status != 0 || len(stdout) > 64 || !strings.Contains(stdout, "... [truncated] ...") || !strings.Contains(stderr, "truncated") || !strings.HasSuffix(stdout, "0123456789\n") {
		t.Fatalf("range emit truncation: status=%d len=%d stdout=%q stderr=%q", status, len(stdout), stdout, stderr)
	}
}

func TestSourceCommandsSearch(t *testing.T) {
	fsys := fstest.MapFS{
		"a.txt":     {Data: []byte("one\nneedle two\nthree\n")},
		"dir/b.txt": {Data: []byte("needle alpha\nno\n")},
		"dir/c.txt": {Data: []byte("nothing\n")},
		"bin.dat":   {Data: []byte("needle\x00in binary\n")},
		"big.txt":   {Data: []byte(strings.Repeat("needle\n", 20))},
		"link.txt":  {Mode: fs.ModeSymlink, Data: []byte("needle\n")},
	}
	cmd := sourceCommand{fsys: fsys, limits: sourceLimits{searchFileLimit: 50}}

	status, stdout, stderr := runSourceForTest(cmd, "search", "needle")
	want := "a.txt:2: needle two\ndir/b.txt:1: needle alpha\n"
	if status != 0 || stdout != want || !strings.Contains(stderr, "skipped 3 file(s)") {
		t.Fatalf("search: status=%d, stdout=%q, stderr=%q; want %q", status, stdout, stderr, want)
	}

	status, stdout, stderr = runSourceForTest(cmd, "search", "needle", "dir")
	if status != 0 || stdout != "dir/b.txt:1: needle alpha\n" || stderr != "" {
		t.Fatalf("search dir: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}

	status, stdout, stderr = runSourceForTest(cmd, "search", "needle|three")
	want = "a.txt:2: needle two\na.txt:3: three\ndir/b.txt:1: needle alpha\n"
	if status != 0 || stdout != want {
		t.Fatalf("search regex alternation: status=%d, stdout=%q, stderr=%q; want %q", status, stdout, stderr, want)
	}

	status, stdout, stderr = runSourceForTest(cmd, "search", "absent-xyz")
	if status != 1 || stdout != "" || !strings.Contains(stderr, "no matches") || !strings.Contains(stderr, "skipped 3 file(s)") {
		t.Fatalf("search no matches: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}

	for _, tc := range []struct {
		args    []string
		status  int
		message string
	}{
		{[]string{"search"}, 2, "requires a regex"},
		{[]string{"search", ""}, 2, "regex"},
		{[]string{"search", "["}, 2, "invalid regex"},
		{[]string{"search", "needle", "missing"}, 1, "no such directory"},
		{[]string{"search", "needle", "a.txt"}, 2, "not a directory"},
	} {
		status, stdout, stderr := runSourceForTest(cmd, tc.args...)
		if status != tc.status || stdout != "" || !strings.Contains(stderr, tc.message) {
			t.Errorf("source %v: status=%d, stdout=%q, stderr=%q; want status=%d message %q", tc.args, status, stdout, stderr, tc.status, tc.message)
		}
	}

	capFS := fstest.MapFS{
		"a.txt": {Data: []byte("needle 1\nneedle 2\nneedle 3\n")},
		"b.txt": {Data: []byte("needle 4\nneedle 5\n")},
	}
	capCmd := sourceCommand{fsys: capFS, limits: sourceLimits{searchLimit: 2}}
	status, stdout, stderr = runSourceForTest(capCmd, "search", "needle")
	if status != 0 || stdout != "a.txt:1: needle 1\na.txt:2: needle 2\n" || !strings.Contains(stderr, "search truncated at 2 hits") {
		t.Fatalf("search cap: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}

	snipFS := fstest.MapFS{
		"long.txt": {Data: []byte("needle " + strings.Repeat("x", 300) + "\n")},
	}
	snipCmd := sourceCommand{fsys: snipFS, limits: sourceLimits{snippetLimit: 20}}
	status, stdout, stderr = runSourceForTest(snipCmd, "search", "needle")
	want = "long.txt:1: needle " + strings.Repeat("x", 13) + "\n"
	if status != 0 || stdout != want || stderr != "" {
		t.Fatalf("search snippet cap: status=%d, stdout=%q, stderr=%q; want %q", status, stdout, stderr, want)
	}

	unreadableFS := failingOpenFS{
		inner: fstest.MapFS{
			"bad.txt":  {Data: []byte("needle bad\n")},
			"good.txt": {Data: []byte("needle good\n")},
		},
		failPath: "bad.txt",
	}
	status, stdout, stderr = runSourceForTest(sourceCommand{fsys: unreadableFS}, "search", "needle")
	if status != 0 || stdout != "good.txt:1: needle good\n" || !strings.Contains(stderr, "skipped 1 file(s)") {
		t.Fatalf("search unreadable skip: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}
}

func TestSourceCommandsPathValidation(t *testing.T) {
	fsys := fstest.MapFS{
		"a.txt":     {Data: []byte("needle\n")},
		"dir/b.txt": {Data: []byte("needle\n")},
	}
	cmd := sourceCommand{fsys: fsys}
	invalid := []string{
		"/etc/passwd",
		"../secret",
		"a/../b",
		"a/./b",
		"./a.txt",
		"a//b",
		"a.txt/",
		`dir\b.txt`,
		"a\x00b",
		"",
		"..",
	}
	for _, path := range invalid {
		for _, args := range [][]string{
			{"read", path},
			{"list", path},
			{"search", "needle", path},
		} {
			status, stdout, stderr := runSourceForTest(cmd, args...)
			if status != 2 || stdout != "" || !strings.Contains(stderr, "invalid path") {
				t.Errorf("source %v: status=%d, stdout=%q, stderr=%q; want status=2 invalid path", args, status, stdout, stderr)
			}
		}
	}

	status, stdout, stderr := runSourceForTest(cmd, "list", ".")
	if status != 0 || !strings.Contains(stdout, "a.txt\n") {
		t.Fatalf("list .: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}
	status, stdout, stderr = runSourceForTest(cmd, "search", "needle", ".")
	if status != 0 || !strings.Contains(stdout, "a.txt:1: needle\n") {
		t.Fatalf("search .: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}
	status, stdout, stderr = runSourceForTest(cmd, "list", "missing")
	if status != 1 || stdout != "" || !strings.Contains(stderr, "no such directory") {
		t.Fatalf("list missing: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}
	status, stdout, stderr = runSourceForTest(cmd, "list", "a.txt")
	if status != 2 || stdout != "" || !strings.Contains(stderr, "not a directory") {
		t.Fatalf("list file: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}
}

func TestSourceCommandsBundledAnchors(t *testing.T) {
	err := fs.WalkDir(os.DirFS("pkg"), ".", func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() {
			return nil
		}
		_, statErr := fs.Stat(bundledFS, "pkg/"+path)
		if d.Name() == "AGENTS.md" {
			if !errors.Is(statErr, fs.ErrNotExist) {
				t.Errorf("bundled FS physically contains %q (stat err=%v)", "pkg/"+path, statErr)
			}
			return nil
		}
		if statErr != nil {
			t.Errorf("bundled FS missing %q: %v", "pkg/"+path, statErr)
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}

	status, stdout, stderr := runProdSourceForTest("list")
	if status != 0 || stderr != "" {
		t.Fatalf("bundled list: status=%d, stderr=%q", status, stderr)
	}
	for _, want := range []string{"main.go\n", "pkg/server/server.go\n", "docs/cli.md\n", "docs/wayland_schema.json\n", "SKILL.md\n"} {
		if !strings.Contains(stdout, want) {
			t.Errorf("bundled list missing %q", want)
		}
	}
	for _, absent := range []string{"AGENTS.md", "assets/", ".github", ".git/"} {
		if strings.Contains(stdout, absent) {
			t.Errorf("bundled list contains excluded %q", absent)
		}
	}

	status, stdout, stderr = runProdSourceForTest("list", "pkg/server")
	if status != 0 || !strings.Contains(stdout, "pkg/server/server.go\n") {
		t.Fatalf("bundled list pkg/server: status=%d, stdout contains server=%t, stderr=%q", status, strings.Contains(stdout, "pkg/server/server.go\n"), stderr)
	}

	for _, tc := range []struct {
		args []string
		want string
	}{
		{[]string{"read", "main.go", "1:1"}, "package main\n"},
		{[]string{"read", "pkg/server/server.go:1:1"}, "package server\n"},
		{[]string{"read", "docs/cli.md", "1:1"}, "# CLI reference\n"},
		{[]string{"read", "docs/wayland_schema.json", "1:1"}, "{\n"},
	} {
		status, stdout, stderr := runProdSourceForTest(tc.args...)
		if status != 0 || stdout != tc.want || stderr != "" {
			t.Errorf("source %v: status=%d, stdout=%q, stderr=%q; want %q", tc.args, status, stdout, stderr, tc.want)
		}
	}

	for _, path := range []string{"assets/axctl.png", "AGENTS.md", "pkg/ipc/AGENTS.md"} {
		status, stdout, stderr := runProdSourceForTest("read", path)
		if status != 1 || stdout != "" || !strings.Contains(stderr, "no such file") {
			t.Errorf("read excluded %q: status=%d, stdout=%q, stderr=%q", path, status, stdout, stderr)
		}
	}

	status, stdout, stderr = runProdSourceForTest("list", "pkg/ipc/AGENTS.md")
	if status != 1 || stdout != "" || !strings.Contains(stderr, "no such directory") {
		t.Fatalf("list excluded: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}

	status, stdout, stderr = runProdSourceForTest("search", "package server", "pkg/server")
	if status != 0 || !strings.Contains(stdout, "pkg/server/server.go:1: package server\n") {
		t.Fatalf("bundled search: status=%d, stdout=%q, stderr=%q", status, stdout, stderr)
	}

	status, stdout, stderr = runProdSourceForTest("read", "pkg/ipc/wayland/client/client.go")
	if status != 0 || len(stdout) > defaultSourceEmitLimit || !strings.Contains(stdout, "... [truncated] ...") || !strings.Contains(stderr, "truncated") || !strings.HasPrefix(stdout, "// Generated by go-wayland-scanner\n") {
		t.Fatalf("bundled large read: status=%d, len=%d, stderr=%q", status, len(stdout), stderr)
	}

	var docsStderr bytes.Buffer
	docsStatus := runDocsCommand("docs", []string{"wayland_schema"}, &bytes.Buffer{}, &docsStderr)
	if docsStatus != 2 || !strings.Contains(docsStderr.String(), "unknown topic") {
		t.Fatalf("wayland_schema docs topic: status=%d, stderr=%q", docsStatus, docsStderr.String())
	}
}

func TestSourceCommandsWriteFailure(t *testing.T) {
	fsys := fstest.MapFS{
		"a.txt": {Data: []byte("needle\n")},
	}
	cmd := sourceCommand{fsys: fsys}
	for _, args := range [][]string{{"list"}, {"read", "a.txt"}, {"search", "needle"}} {
		var stderr bytes.Buffer
		status := cmd.run(args, failingDocsWriter{}, &stderr)
		if status != 1 || !strings.Contains(stderr.String(), io.ErrClosedPipe.Error()) {
			t.Errorf("source %v with failing stdout: status=%d, stderr=%q", args, status, stderr.String())
		}
	}
	var stderr bytes.Buffer
	status := runSourceCommand(nil, failingDocsWriter{}, &stderr)
	if status != 1 || !strings.Contains(stderr.String(), io.ErrClosedPipe.Error()) {
		t.Errorf("source help with failing stdout: status=%d, stderr=%q", status, stderr.String())
	}
}
