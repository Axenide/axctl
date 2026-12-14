package main

import (
	"bytes"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"
)

func canonicalDocsPage(t *testing.T, path string) []byte {
	t.Helper()
	absolutePath, err := filepath.Abs(path)
	if err != nil {
		t.Fatal(err)
	}
	page, err := os.ReadFile(absolutePath)
	if err != nil {
		t.Fatal(err)
	}
	return page
}

func docsCommandOutput(command string, args ...string) (int, string, string) {
	var stdout, stderr bytes.Buffer
	status := runDocsCommand(command, args, &stdout, &stderr)
	return status, stdout.String(), stderr.String()
}

func TestDocsCommandsCanonicalPages(t *testing.T) {
	topics, err := bundledDocsTopics()
	if err != nil {
		t.Fatal(err)
	}
	check := func(path, command string, args ...string) {
		t.Helper()
		status, stdout, stderr := docsCommandOutput(command, args...)
		if status != 0 || stderr != "" || stdout != string(canonicalDocsPage(t, path)) {
			t.Fatalf("%s %v: status=%d, stderr=%q, stdout matches canonical bytes=%t", command, args, status, stderr, stdout == string(canonicalDocsPage(t, path)))
		}
	}
	check("SKILL.md", "skill")
	check("SKILL.md", "docs", "skill")
	check("docs/README.md", "docs")
	check("docs/README.md", "docs", "index")
	for _, topic := range topics {
		check(topic.path, "docs", topic.name)
	}
}

func TestDocsCommandsHelp(t *testing.T) {
	topics, err := bundledDocsTopics()
	if err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, topic := range topics {
		names = append(names, topic.name)
	}
	sort.Strings(names)
	for _, flag := range []string{"--help", "-h"} {
		status, stdout, stderr := docsCommandOutput("docs", flag)
		if status != 0 || stderr != "" || !strings.Contains(stdout, "axctl docs find <query>") || !strings.Contains(stdout, "Topics: "+strings.Join(names, ", ")+"\n") {
			t.Fatalf("docs %s: status=%d, stdout=%q, stderr=%q", flag, status, stdout, stderr)
		}
		status, stdout, stderr = docsCommandOutput("skill", flag)
		if status != 0 || stderr != "" || !strings.Contains(stdout, "Usage: axctl skill") {
			t.Fatalf("skill %s: status=%d, stdout=%q, stderr=%q", flag, status, stdout, stderr)
		}
	}
}

func TestDocsCommandsSearch(t *testing.T) {
	topics, err := bundledDocsTopics()
	if err != nil {
		t.Fatal(err)
	}
	sort.Slice(topics, func(i, j int) bool { return topics[i].name < topics[j].name })
	var expected strings.Builder
	for _, topic := range topics {
		for i, line := range strings.Split(string(canonicalDocsPage(t, topic.path)), "\n") {
			if strings.Contains(strings.ToLower(line), "unix socket") {
				fmt.Fprintf(&expected, "%s:%d: %s\n", topic.name, i+1, line)
			}
		}
	}
	if expected.Len() == 0 {
		t.Fatal("canonical corpus does not contain the test phrase")
	}
	for _, args := range [][]string{{"find", "uNiX SoCkEt"}, {"find", "uNiX", "SoCkEt"}} {
		status, stdout, stderr := docsCommandOutput("docs", args...)
		if status != 0 || stderr != "" || stdout != expected.String() {
			t.Fatalf("docs %v: status=%d, stdout=%q, stderr=%q; want stdout=%q", args, status, stdout, stderr, expected.String())
		}
	}
}

func TestDocsCommandsErrors(t *testing.T) {
	for _, tc := range []struct {
		command string
		args    []string
		status  int
		message string
	}{
		{"docs", []string{"find"}, 2, "nonblank"},
		{"docs", []string{"find", " \t "}, 2, "nonblank"},
		{"docs", []string{"find", "nonexistent axctl search fixture 80e6763b"}, 1, "no matches"},
		{"docs", []string{"unknown"}, 2, "unknown topic"},
		{"docs", []string{"cli.md"}, 2, "unknown topic"},
		{"docs", []string{"../SKILL.md"}, 2, "unknown topic"},
		{"docs", []string{"index", "extra"}, 2, "single topic"},
		{"skill", []string{"extra"}, 2, "no arguments"},
	} {
		status, stdout, stderr := docsCommandOutput(tc.command, tc.args...)
		if status != tc.status || stdout != "" || !strings.Contains(stderr, tc.message) {
			t.Errorf("%s %v: status=%d, stdout=%q, stderr=%q", tc.command, tc.args, status, stdout, stderr)
		}
	}
}

type failingDocsWriter struct{}

func (failingDocsWriter) Write([]byte) (int, error) {
	return 0, io.ErrClosedPipe
}

func TestDocsCommandsWriteFailure(t *testing.T) {
	for _, args := range [][]string{nil, {"--help"}, {"find", "unix socket"}} {
		var stderr bytes.Buffer
		status := runDocsCommand("docs", args, failingDocsWriter{}, &stderr)
		if status != 1 || !strings.Contains(stderr.String(), io.ErrClosedPipe.Error()) {
			t.Errorf("docs %v: status=%d, stderr=%q", args, status, stderr.String())
		}
	}
}
