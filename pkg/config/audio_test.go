package config

import (
	"os"
	"path/filepath"
	"testing"
)

func TestAudioConfigInheritsAndOverrides(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "config.toml")
	if err := os.WriteFile(filepath.Join(dir, "audio.toml"), []byte("[audio]\nbackend = \"pulse\"\n"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("include = ['audio.toml']\n[audio]\nbackend = \"auto\"\n"), 0600); err != nil {
		t.Fatal(err)
	}
	config, err := LoadConfig(path)
	if err != nil {
		t.Fatal(err)
	}
	audio := config.Audio
	if audio == nil || audio.Backend != "auto" {
		t.Fatalf("audio settings = %+v", audio)
	}
}
