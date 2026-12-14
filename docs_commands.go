package main

import (
	"embed"
	"fmt"
	"io"
	"sort"
	"strings"
)

//go:embed SKILL.md docs/README.md docs/architecture.md docs/cli.md docs/compositors.md docs/configuration.md docs/data-model.md docs/events.md docs/ipc-api.md docs/services.md
var bundledDocs embed.FS

type docsTopic struct {
	name string
	path string
}

func bundledDocsTopics() ([]docsTopic, error) {
	entries, err := bundledDocs.ReadDir("docs")
	if err != nil {
		return nil, err
	}
	topics := []docsTopic{{name: "skill", path: "SKILL.md"}}
	seen := map[string]bool{"find": true, "skill": true}
	for _, entry := range entries {
		filename := entry.Name()
		name := strings.ToLower(strings.TrimSuffix(filename, ".md"))
		if filename == "README.md" {
			name = "index"
		}
		if seen[name] {
			return nil, fmt.Errorf("conflicting documentation topic %q", name)
		}
		seen[name] = true
		topics = append(topics, docsTopic{name: name, path: "docs/" + filename})
	}
	sort.Slice(topics, func(i, j int) bool { return topics[i].name < topics[j].name })
	return topics, nil
}

func runDocsCommand(command string, args []string, stdout, stderr io.Writer) int {
	report := func(status int, format string, values ...any) int {
		fmt.Fprintf(stderr, "axctl %s: %s\n", command, fmt.Sprintf(format, values...))
		return status
	}
	checkOutput := func(err error) int {
		if err != nil {
			return report(1, "cannot write output: %v", err)
		}
		return 0
	}
	help := len(args) == 1 && (args[0] == "--help" || args[0] == "-h")
	if command == "skill" {
		if help {
			_, err := fmt.Fprintln(stdout, "Usage: axctl skill\nPrint the bundled agent guide.")
			return checkOutput(err)
		}
		if len(args) != 0 {
			return report(2, "expected no arguments; see axctl skill --help")
		}
	}

	topics, err := bundledDocsTopics()
	if err != nil {
		return report(1, "cannot load documentation: %v", err)
	}
	name := "index"
	switch {
	case command == "skill":
		name = "skill"
	case help:
		names := make([]string, 0, len(topics))
		for _, topic := range topics {
			names = append(names, topic.name)
		}
		_, err := fmt.Fprintf(stdout, "Usage: axctl docs [topic]\n       axctl docs find <query>\n\nTopics: %s\n", strings.Join(names, ", "))
		return checkOutput(err)
	case len(args) > 0 && args[0] == "find":
		query := strings.Join(args[1:], " ")
		if strings.TrimSpace(query) == "" {
			return report(2, "find requires a nonblank query; see axctl docs --help")
		}
		queryLower := strings.ToLower(query)
		found := false
		for _, topic := range topics {
			page, err := bundledDocs.ReadFile(topic.path)
			if err != nil {
				return report(1, "cannot read topic %q: %v", topic.name, err)
			}
			for i, line := range strings.Split(string(page), "\n") {
				if strings.Contains(strings.ToLower(line), queryLower) {
					found = true
					if _, err := fmt.Fprintf(stdout, "%s:%d: %s\n", topic.name, i+1, line); err != nil {
						return checkOutput(err)
					}
				}
			}
		}
		if !found {
			return report(1, "no matches for %q", query)
		}
		return 0
	case len(args) > 1:
		return report(2, "expected a single topic; see axctl docs --help")
	case len(args) == 1:
		name = args[0]
	}

	for _, topic := range topics {
		if topic.name != name {
			continue
		}
		page, err := bundledDocs.ReadFile(topic.path)
		if err != nil {
			return report(1, "cannot read topic %q: %v", name, err)
		}
		_, err = stdout.Write(page)
		return checkOutput(err)
	}
	return report(2, "unknown topic %q; see axctl docs --help", name)
}
