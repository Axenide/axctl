package applications

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
)

type Action struct {
	ID   string `json:"id"`
	Name string `json:"name"`
	Exec string `json:"exec"`
}

type Entry struct {
	ID               string   `json:"id"`
	Path             string   `json:"path"`
	Name             string   `json:"name"`
	GenericName      string   `json:"genericName,omitempty"`
	Comment          string   `json:"comment,omitempty"`
	Icon             string   `json:"icon,omitempty"`
	Exec             string   `json:"exec,omitempty"`
	Command          []string `json:"command,omitempty"`
	Categories       []string `json:"categories,omitempty"`
	Keywords         []string `json:"keywords,omitempty"`
	MimeTypes        []string `json:"mimeTypes,omitempty"`
	Actions          []Action `json:"actions,omitempty"`
	WorkingDirectory string   `json:"workingDirectory,omitempty"`
	StartupWMClass   string   `json:"startupWMClass,omitempty"`
	TryExec          string   `json:"tryExec,omitempty"`
	DBusActivatable  bool     `json:"dbusActivatable,omitempty"`
	NoDisplay        bool     `json:"noDisplay,omitempty"`
	Hidden           bool     `json:"hidden,omitempty"`
	Terminal         bool     `json:"terminal,omitempty"`
	OnlyShowIn       []string `json:"onlyShowIn,omitempty"`
	NotShowIn        []string `json:"notShowIn,omitempty"`
}

type Catalog struct {
	mu      sync.RWMutex
	dirs    []string
	current []string
	entries map[string]Entry
	usage   *UsageStore
	locale  string
}

func NewCatalog() (*Catalog, error) {
	dirs := applicationDirs()
	usage, err := NewUsageStore()
	if err != nil {
		return nil, err
	}
	c := &Catalog{
		dirs:    dirs,
		entries: make(map[string]Entry),
		usage:   usage,
		locale:  localeName(),
	}
	if err := c.Refresh(); err != nil {
		return nil, err
	}
	return c, nil
}

func (c *Catalog) Refresh() error {
	entries := make(map[string]Entry)
	seen := make(map[string]bool)
	for _, root := range c.dirs {
		err := filepath.WalkDir(root, func(path string, item fs.DirEntry, walkErr error) error {
			if walkErr != nil {
				if errors.Is(walkErr, os.ErrNotExist) || errors.Is(walkErr, os.ErrPermission) {
					if item != nil && item.IsDir() {
						return filepath.SkipDir
					}
					return nil
				}
				return walkErr
			}
			if item.IsDir() || !strings.HasSuffix(strings.ToLower(item.Name()), ".desktop") {
				return nil
			}
			rel, err := filepath.Rel(root, path)
			if err != nil {
				return nil
			}
			id := strings.ReplaceAll(filepath.ToSlash(rel), "/", "-")
			if seen[id] {
				return nil
			}
			seen[id] = true
			entry, err := parseEntry(path, id, c.locale)
			if err != nil {
				return nil
			}
			entries[id] = entry
			return nil
		})
		if err != nil && !errors.Is(err, os.ErrNotExist) && !errors.Is(err, os.ErrPermission) {
			return fmt.Errorf("scan applications in %s: %w", root, err)
		}
	}
	current := make([]string, 0, len(entries))
	for id, entry := range entries {
		if entry.Hidden || entry.NoDisplay || !entryAllowed(entry) || !tryExecAvailable(entry.TryExec) {
			continue
		}
		current = append(current, id)
	}
	sort.Slice(current, func(i, j int) bool {
		left, right := entries[current[i]], entries[current[j]]
		if left.Name == right.Name {
			return left.ID < right.ID
		}
		return strings.ToLower(left.Name) < strings.ToLower(right.Name)
	})
	c.mu.Lock()
	c.entries = entries
	c.current = current
	c.mu.Unlock()
	return nil
}

func (c *Catalog) List() []Entry {
	c.mu.RLock()
	defer c.mu.RUnlock()
	result := make([]Entry, 0, len(c.current))
	for _, id := range c.current {
		result = append(result, c.entries[id])
	}
	return result
}

func (c *Catalog) Top(limit int) []SearchResult {
	entries := c.List()
	if limit <= 0 {
		limit = len(entries)
	}
	result := make([]SearchResult, 0, len(entries))
	for _, entry := range entries {
		usage := c.usage.Score(entry.ID)
		result = append(result, SearchResult{Entry: entry, UsageScore: usage, TotalScore: usage})
	}
	sort.SliceStable(result, func(i, j int) bool {
		if result[i].UsageScore != result[j].UsageScore {
			return result[i].UsageScore > result[j].UsageScore
		}
		return strings.ToLower(result[i].Name) < strings.ToLower(result[j].Name)
	})
	if limit < len(result) {
		result = result[:limit]
	}
	return result
}

func (c *Catalog) Get(id string) (Entry, bool) {
	c.mu.RLock()
	defer c.mu.RUnlock()
	entry, ok := c.entries[id]
	return entry, ok && !entry.Hidden
}

func (c *Catalog) Resolve(identity string) (Entry, bool) {
	c.mu.RLock()
	defer c.mu.RUnlock()
	identity = strings.ToLower(strings.TrimSuffix(identity, ".desktop"))
	for _, entry := range c.entries {
		if entry.Hidden {
			continue
		}
		if strings.ToLower(strings.TrimSuffix(entry.ID, ".desktop")) == identity ||
			strings.ToLower(entry.StartupWMClass) == identity ||
			strings.ToLower(entry.Name) == identity ||
			(len(entry.Command) > 0 && strings.ToLower(filepath.Base(entry.Command[0])) == identity) {
			return entry, true
		}
	}
	return Entry{}, false
}

func (c *Catalog) Search(query string, limit int) []SearchResult {
	query = strings.TrimSpace(strings.ToLower(query))
	if query == "" {
		return []SearchResult{}
	}
	if limit <= 0 {
		limit = 10
	}
	entries := c.List()
	results := make([]SearchResult, 0)
	for _, entry := range entries {
		score := scoreEntry(entry, query)
		if score == 0 {
			continue
		}
		usage := c.usage.Score(entry.ID)
		results = append(results, SearchResult{Entry: entry, Score: score, UsageScore: usage, TotalScore: score + usage})
	}
	sort.SliceStable(results, func(i, j int) bool {
		if results[i].TotalScore != results[j].TotalScore {
			return results[i].TotalScore > results[j].TotalScore
		}
		return strings.ToLower(results[i].Name) < strings.ToLower(results[j].Name)
	})
	if len(results) > limit {
		results = results[:limit]
	}
	return results
}

type SearchResult struct {
	Entry
	Score      int `json:"score"`
	UsageScore int `json:"usageScore"`
	TotalScore int `json:"totalScore"`
}

func (c *Catalog) RecordUsage(id string) error {
	return c.usage.Record(id)
}
