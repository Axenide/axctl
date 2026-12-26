package config

import (
	"os"
	"path/filepath"
	"testing"
)

func TestBluetoothConfigInheritsAndOverrides(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "config.toml")
	if err := os.WriteFile(filepath.Join(dir, "bluetooth.toml"), []byte("[bluetooth]\nenabled = true\nagent_capability = \"KeyboardDisplay\"\n"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("include = ['bluetooth.toml']\n[bluetooth]\nagent_capability = \"DisplayOnly\"\n"), 0600); err != nil {
		t.Fatal(err)
	}
	config, err := LoadConfig(path)
	if err != nil {
		t.Fatal(err)
	}
	bluetooth := config.Bluetooth
	if bluetooth == nil || bluetooth.Enabled == nil || !*bluetooth.Enabled || bluetooth.AgentCapability == nil || *bluetooth.AgentCapability != "DisplayOnly" {
		t.Fatalf("bluetooth settings = %+v", bluetooth)
	}
}
