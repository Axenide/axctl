package config

import (
	"os"
	"path/filepath"
	"testing"
)

func TestLoadConfigUnifiedModel(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "config.toml")
	content := `
[appearance.gaps]
inner = 12

[appearance.animations]
enabled = true
workspace_style = "slidefadevert"

[[keybinds]]
modifiers = ["SUPER"]
key = "Return"
dispatcher = "exec"
argument = "foot"
enabled = true

[[window_rules]]
match = "class:foot"
float = true

[[layer_rules]]
namespace = "waybar"
blur = true
`
	if err := os.WriteFile(path, []byte(content), 0644); err != nil {
		t.Fatal(err)
	}
	cfg, err := LoadConfig(path)
	if err != nil {
		t.Fatalf("LoadConfig: %v", err)
	}
	ipcCfg := cfg.ToIPCConfig()
	if ipcCfg.Appearance.Gaps == nil || ipcCfg.Appearance.Gaps.Inner == nil || *ipcCfg.Appearance.Gaps.Inner != 12 {
		t.Fatalf("gaps = %+v", ipcCfg.Appearance.Gaps)
	}
	if ipcCfg.Appearance.Animations == nil || ipcCfg.Appearance.Animations.WorkspaceStyle == nil || *ipcCfg.Appearance.Animations.WorkspaceStyle != "slidefadevert" {
		t.Fatalf("workspace_style not decoded via toml tag: %+v", ipcCfg.Appearance.Animations)
	}
	if len(ipcCfg.Keybinds.Custom) != 1 || ipcCfg.Keybinds.Custom[0].Key != "Return" {
		t.Fatalf("keybinds = %+v", ipcCfg.Keybinds.Custom)
	}
	if len(ipcCfg.WindowRules) != 1 || ipcCfg.WindowRules[0].Float == nil || !*ipcCfg.WindowRules[0].Float {
		t.Fatalf("window rules = %+v", ipcCfg.WindowRules)
	}
	if len(ipcCfg.LayerRules) != 1 || ipcCfg.LayerRules[0].Namespace != "waybar" {
		t.Fatalf("layer rules = %+v", ipcCfg.LayerRules)
	}
}
