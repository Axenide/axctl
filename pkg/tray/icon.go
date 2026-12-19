package tray

import (
	"os"
	"path/filepath"
	"strings"
)

func resolveThemeIcon(themePath, name string) string {
	if !filepath.IsAbs(themePath) || name == "" || name == "." || name == ".." || strings.ContainsAny(name, `/\`) {
		return ""
	}
	names := []string{name}
	switch strings.ToLower(filepath.Ext(name)) {
	case ".png", ".svg", ".xpm":
	default:
		names = []string{name + ".png", name + ".svg", name + ".xpm"}
	}

	themePath = filepath.Clean(themePath)
	root, err := os.OpenRoot(themePath)
	if err != nil {
		return ""
	}
	defer root.Close()

	find := func(dir string) string {
		for _, name := range names {
			candidate := filepath.Join(dir, name)
			if info, err := root.Stat(candidate); err == nil && info.Mode().IsRegular() {
				return filepath.Join(themePath, candidate)
			}
		}
		return ""
	}
	if path := find("."); path != "" {
		return path
	}
	for _, size := range []string{"32x32", "24x24", "22x22", "16x16", "48x48", "64x64", "128x128", "256x256", "scalable"} {
		for _, category := range []string{"status", "apps"} {
			if path := find(filepath.Join("hicolor", size, category)); path != "" {
				return path
			}
		}
	}
	return ""
}
