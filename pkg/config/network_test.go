package config

import (
	"os"
	"path/filepath"
	"testing"
)

func TestNetworkConfigInheritsAndOverrides(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "config.toml")
	if err := os.WriteFile(filepath.Join(dir, "net.toml"), []byte("[network]\nwifi_backend = \"iwd\"\nlink_backend = \"networkmanager\"\n"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("include = ['net.toml']\n[network]\nwifi_backend = \"wpa_supplicant\"\nvpn_backend = \"networkmanager\"\nradio_backend = \"rfkill\"\n"), 0600); err != nil {
		t.Fatal(err)
	}
	config, err := LoadConfig(path)
	if err != nil {
		t.Fatal(err)
	}
	network := config.Network
	if network == nil || network.WifiBackend != "wpa_supplicant" || network.LinkBackend != "networkmanager" || network.VpnBackend != "networkmanager" || network.RadioBackend != "rfkill" {
		t.Fatalf("network settings = %+v", network)
	}
}
