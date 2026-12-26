package main

import (
	"errors"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"testing"

	"axctl/pkg/ipc"
	"axctl/pkg/ipc/hyprland"
	"axctl/pkg/ipc/mango"
	"axctl/pkg/ipc/niri"
)

var compositorAdapters = map[string]bool{
	"axctl/pkg/ipc/hyprland": true,
	"axctl/pkg/ipc/niri":     true,
	"axctl/pkg/ipc/mango":    true,
}

var leafServices = map[string]bool{
	"axctl/pkg/applications":  true,
	"axctl/pkg/audio":         true,
	"axctl/pkg/audio/pulse":   true,
	"axctl/pkg/bluetooth":     true,
	"axctl/pkg/brightness":    true,
	"axctl/pkg/clipboard":     true,
	"axctl/pkg/darkmode":      true,
	"axctl/pkg/icons":         true,
	"axctl/pkg/idle":          true,
	"axctl/pkg/keymon":        true,
	"axctl/pkg/mpris":         true,
	"axctl/pkg/network":       true,
	"axctl/pkg/notifications": true,
	"axctl/pkg/screenshot":    true,
	"axctl/pkg/transport":     true,
	"axctl/pkg/tray":          true,
}

// archViolations checks the dependency rules documented in
// DDD-SOLID-REPORT.md against a package import graph (package -> imports).
func archViolations(graph map[string][]string) []string {
	var violations []string
	for pkg, imports := range graph {
		for _, imp := range imports {
			if !strings.HasPrefix(imp, "axctl/") || imp == pkg {
				continue
			}
			waylandGen := strings.HasPrefix(imp, "axctl/pkg/ipc/wayland/")
			switch {
			case pkg == "axctl/pkg/config" && imp != "axctl/pkg/ipc":
				violations = append(violations, pkg+" must only import axctl/pkg/ipc from axctl, got "+imp)
			case compositorAdapters[pkg] && imp != "axctl/pkg/ipc" && !waylandGen:
				violations = append(violations, pkg+" adapter must only import axctl/pkg/ipc (or generated wayland), got "+imp)
			case pkg == "axctl/pkg/ipc":
				violations = append(violations, "axctl/pkg/ipc must not import axctl packages, got "+imp)
			case pkg == "axctl/pkg/ipc/mock" && imp != "axctl/pkg/ipc":
				violations = append(violations, "axctl/pkg/ipc/mock must only import axctl/pkg/ipc, got "+imp)
			case pkg == "axctl/pkg/server" && compositorAdapters[imp]:
				violations = append(violations, "axctl/pkg/server must not import compositor adapters, got "+imp)
			case leafServices[pkg] && (imp == "axctl/pkg/server" || imp == "axctl/pkg/config" || compositorAdapters[imp]):
				violations = append(violations, pkg+" leaf service must not import "+imp)
			}
		}
	}
	sort.Strings(violations)
	return violations
}

func importGraph(t *testing.T) map[string][]string {
	t.Helper()
	_, file, _, ok := runtime.Caller(0)
	if !ok {
		t.Fatal("cannot locate source file")
	}
	root := filepath.Dir(file)
	graph := map[string][]string{}
	err := filepath.WalkDir(root, func(path string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() {
			if d.Name() == "vendor" || strings.HasPrefix(d.Name(), ".") {
				return filepath.SkipDir
			}
			return nil
		}
		if !strings.HasSuffix(path, ".go") || strings.HasSuffix(path, "_test.go") {
			return nil
		}
		rel, _ := filepath.Rel(root, filepath.Dir(path))
		pkg := "axctl"
		if rel != "." {
			pkg = "axctl/" + filepath.ToSlash(rel)
		}
		fset := token.NewFileSet()
		f, err := parser.ParseFile(fset, path, nil, parser.ImportsOnly)
		if err != nil {
			return err
		}
		for _, imp := range f.Imports {
			graph[pkg] = append(graph[pkg], strings.Trim(imp.Path.Value, `"`))
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return graph
}

// Architectural fitness function: dependency rules must hold in the real
// tree. If this fails, fix the import, not the test, unless the rule
// itself is being deliberately changed (update DDD-SOLID-REPORT.md too).
func TestArchitectureDependencyRules(t *testing.T) {
	violations := archViolations(importGraph(t))
	if len(violations) > 0 {
		t.Fatalf("architecture violations:\n%s", strings.Join(violations, "\n"))
	}
}

func TestArchViolationsCatchesSyntheticBreaches(t *testing.T) {
	graph := map[string][]string{
		"axctl/pkg/config":       {"axctl/pkg/server"},
		"axctl/pkg/ipc/niri":     {"axctl/pkg/server"},
		"axctl/pkg/server":       {"axctl/pkg/ipc/mango"},
		"axctl/pkg/ipc":          {"axctl/pkg/config"},
		"axctl/pkg/tray":         {"axctl/pkg/server"},
		"axctl/pkg/ipc/mock":     {"axctl/pkg/tray"},
		"axctl/pkg/ipc/mango":    {"axctl/pkg/ipc/wayland/client"}, // allowed generated
		"axctl/pkg/applications": {"github.com/godbus/dbus/v5"},    // allowed external
	}
	got := archViolations(graph)
	if len(got) != 6 {
		t.Fatalf("expected 6 violations, got %d: %v", len(got), got)
	}
	clean := map[string][]string{
		"axctl/pkg/config":   {"axctl/pkg/ipc"},
		"axctl/pkg/server":   {"axctl/pkg/ipc", "axctl/pkg/tray"},
		"axctl/pkg/ipc/niri": {"axctl/pkg/ipc"},
	}
	if v := archViolations(clean); len(v) != 0 {
		t.Fatalf("clean graph flagged: %v", v)
	}
}

// Shared contract example (Liskov): operations a backend honestly cannot
// perform must report ipc.ErrNotSupported rather than fake success. These
// three calls never touch a socket on zero-value adapters.
func TestAdaptersReportUnsupportedHonestly(t *testing.T) {
	hypr := &hyprland.Hyprland{}
	if err := hypr.SetLayoutProperty("1", "k", "v"); !errors.Is(err, ipc.ErrNotSupported) {
		t.Fatalf("hyprland SetLayoutProperty = %v, want ErrNotSupported", err)
	}
	if err := hypr.ToggleOverview(); !errors.Is(err, ipc.ErrNotSupported) {
		t.Fatalf("hyprland ToggleOverview = %v, want ErrNotSupported", err)
	}
	ni := &niri.Niri{}
	if _, err := ni.GetConfig("anything"); !errors.Is(err, ipc.ErrNotSupported) {
		t.Fatalf("niri GetConfig = %v, want ErrNotSupported", err)
	}
	ma := &mango.Mango{}
	if err := ma.ToggleGroup("1"); !errors.Is(err, ipc.ErrNotSupported) {
		t.Fatalf("mango ToggleGroup = %v, want ErrNotSupported", err)
	}
	if _, err := ma.GetConfig("anything"); !errors.Is(err, ipc.ErrNotSupported) {
		t.Fatalf("mango GetConfig = %v, want ErrNotSupported", err)
	}
	// BundleOf must fill every capability for each real adapter type.
	for name, bundle := range map[string]ipc.Bundle{
		"hyprland": ipc.BundleOf(hypr),
		"niri":     ipc.BundleOf(ni),
		"mango":    ipc.BundleOf(ma),
	} {
		if bundle.IsZero() || bundle.Windows == nil || bundle.Configs == nil || bundle.Events == nil {
			t.Fatalf("%s bundle incomplete: %+v", name, bundle)
		}
		if bundle.BackendName() != name {
			t.Fatalf("%s bundle name = %q", name, bundle.BackendName())
		}
	}
}
