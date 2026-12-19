package tray

import (
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/godbus/dbus/v5"
	"github.com/godbus/dbus/v5/prop"
)

func writeThemeIcon(t *testing.T, root, name string) string {
	t.Helper()
	path := filepath.Join(root, name)
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, nil, 0644); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestResolveThemeIcon(t *testing.T) {
	base := t.TempDir()
	root := filepath.Join(base, "icons")
	spotify := writeThemeIcon(t, root, "spotify-linux-32.png")
	writeThemeIcon(t, root, "hicolor/32x32/apps/spotify-linux-32.png")
	dropbox := writeThemeIcon(t, root, "hicolor/16x16/status/dropboxstatus-idle.png")
	explicit := writeThemeIcon(t, root, "hicolor/scalable/apps/example.svg")
	outside := writeThemeIcon(t, base, "outside.png")
	if err := os.Symlink("../"+filepath.Base(outside), filepath.Join(root, "escape.png")); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(root, "directory.xpm"), 0755); err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct{ root, name, want string }{
		{root, "spotify-linux-32", spotify},
		{root, "dropboxstatus-idle", dropbox},
		{root, "example.svg", explicit},
		{root, "unknown", ""},
		{root, "../outside.png", ""},
		{root, "hicolor/16x16/status/dropboxstatus-idle", ""},
		{root, "escape", ""},
		{root, "directory.xpm", ""},
		{"icons", "spotify-linux-32", ""},
	} {
		if got := resolveThemeIcon(tc.root, tc.name); got != tc.want {
			t.Errorf("resolveThemeIcon(%q, %q) = %q, want %q", tc.root, tc.name, got, tc.want)
		}
	}
}

func TestStatusNotifierIconThemePathRefresh(t *testing.T) {
	t.Setenv("AXCTL_TRAY", "1")
	t.Setenv("XDG_RUNTIME_DIR", filepath.Join(t.TempDir(), "runtime"))
	t.Setenv("XDG_CACHE_HOME", filepath.Join(t.TempDir(), "cache"))

	conn, err := dbus.ConnectSessionBus()
	if err != nil {
		t.Skipf("session D-Bus is unavailable: %v", err)
	}
	defer conn.Close()
	service, err := New()
	if err != nil {
		t.Fatal(err)
	}
	if err := service.Start(); err != nil {
		t.Fatal(err)
	}
	defer service.Close()

	const itemName = "org.example.ThemePathItem"
	if reply, err := conn.RequestName(itemName, dbus.NameFlagDoNotQueue); err != nil || reply != dbus.RequestNameReplyPrimaryOwner {
		t.Fatalf("request item name: reply %v, error %v", reply, err)
	}
	const path = dbus.ObjectPath("/StatusNotifierItem")
	const iconName = "spotify-linux-32"
	initialRoot, updatedRoot := t.TempDir(), t.TempDir()
	initial := writeThemeIcon(t, initialRoot, iconName+".png")
	updated := writeThemeIcon(t, updatedRoot, iconName+".png")
	properties, err := prop.Export(conn, path, prop.Map{itemInterface: {
		"Title":         {Value: "Theme Path Item"},
		"IconName":      {Value: iconName, Emit: prop.EmitFalse},
		"IconThemePath": {Value: initialRoot, Emit: prop.EmitFalse},
	}})
	if err != nil {
		t.Fatal(err)
	}
	events, unsubscribe := service.Subscribe()
	defer unsubscribe()
	if err := conn.Object(watcherName, watcherPath).Call(watcherInterface+".RegisterStatusNotifierItem", 0, itemName).Err; err != nil {
		t.Fatal(err)
	}

	waitForIcon := func(name, iconPath string) {
		t.Helper()
		timer := time.NewTimer(3 * time.Second)
		defer timer.Stop()
		for {
			select {
			case event := <-events:
				for _, item := range event.Items {
					if event.Type == "changed" && item.Service == itemName && item.IconName == name && item.IconPath == iconPath {
						return
					}
				}
			case <-timer.C:
				t.Fatalf("no update with name %q and path %q; items: %#v", name, iconPath, service.List())
			}
		}
	}

	waitForIcon(iconName, initial)
	properties.SetMust(itemInterface, "IconThemePath", updatedRoot)
	if err := conn.Emit(path, itemInterface+".NewIconThemePath", updatedRoot); err != nil {
		t.Fatal(err)
	}
	waitForIcon(iconName, updated)

	writeThemeIcon(t, filepath.Dir(updatedRoot), "outside.png")
	for _, name := range []string{"unknown", "../outside.png"} {
		properties.SetMust(itemInterface, "IconName", name)
		if err := conn.Emit(path, itemInterface+".NewIcon"); err != nil {
			t.Fatal(err)
		}
		waitForIcon(name, "")
	}
}
