package config

import (
	"os"
	"path/filepath"
	"testing"
)

func TestClipboardConfigInheritsAndOverrides(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "config.toml")
	if err := os.WriteFile(filepath.Join(dir, "desktop.toml"), []byte("[clipboard]\nenabled = true\nhistory = true\n"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("include = ['desktop.toml']\n[clipboard]\nhistory = false\n"), 0600); err != nil {
		t.Fatal(err)
	}
	config, err := LoadConfig(path)
	if err != nil {
		t.Fatal(err)
	}
	clipboard := config.Clipboard
	if clipboard == nil || clipboard.Enabled == nil || !*clipboard.Enabled || clipboard.History == nil || *clipboard.History {
		t.Fatalf("clipboard settings = %+v", clipboard)
	}
}
