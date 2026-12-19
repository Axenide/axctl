package applications

import (
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"testing"
	"time"

	"golang.org/x/sys/unix"
)

func TestParseEntryLocalizedFieldsAndActions(t *testing.T) {
	path := filepath.Join(t.TempDir(), "demo.desktop")
	contents := `[Desktop Entry]
Type=Application
Name=Demo
Name[es]=Demostración
GenericName=Viewer
Exec=demo --title "%c" %U
Icon=demo-icon
Keywords=photo;image;
Actions=NewWindow;
StartupWMClass=DemoWindow
DBusActivatable=true

[Desktop Action NewWindow]
Name=New Window
Exec=demo --new-window
`
	if err := os.WriteFile(path, []byte(contents), 0o600); err != nil {
		t.Fatal(err)
	}
	entry, err := parseEntry(path, "demo.desktop", "es_MX")
	if err != nil {
		t.Fatal(err)
	}
	if entry.Name != "Demostración" || entry.GenericName != "Viewer" || !entry.DBusActivatable {
		t.Fatalf("unexpected entry fields: %+v", entry)
	}
	if !reflect.DeepEqual(entry.Keywords, []string{"photo", "image"}) || len(entry.Actions) != 1 {
		t.Fatalf("unexpected keywords or actions: %+v", entry)
	}
	argv, err := expandExec(entry.Exec, entry, []string{"file:///tmp/photo.png"})
	if err != nil {
		t.Fatal(err)
	}
	want := []string{"demo", "--title", "Demostración", "file:///tmp/photo.png"}
	if !reflect.DeepEqual(argv, want) {
		t.Fatalf("expandExec() = %#v, want %#v", argv, want)
	}
}

func TestBottlesDesktopExecKeepsSingleQuotedArguments(t *testing.T) {
	path := filepath.Join(t.TempDir(), "fl-studio.desktop")
	writeDesktopTestFile(t, path, "Name=FL Studio\nExec=bottles-cli run -p 'FL Studio' -b 'FL Studio 25' -- %u\n")
	entry, err := parseEntry(path, "fl-studio.desktop", "C")
	if err != nil {
		t.Fatal(err)
	}

	wantCommand := []string{"bottles-cli", "run", "-p", "FL Studio", "-b", "FL Studio 25", "--", "%u"}
	if !reflect.DeepEqual(entry.Command, wantCommand) {
		t.Fatalf("entry.Command = %#v, want %#v", entry.Command, wantCommand)
	}

	argv, err := expandExec(entry.Exec, entry, nil)
	if err != nil {
		t.Fatal(err)
	}
	wantArgv := []string{"bottles-cli", "run", "-p", "FL Studio", "-b", "FL Studio 25", "--"}
	if !reflect.DeepEqual(argv, wantArgv) {
		t.Fatalf("expandExec() = %#v, want %#v", argv, wantArgv)
	}
}

func TestRefreshDesktopFilePrecedenceAndVisibility(t *testing.T) {
	user := t.TempDir()
	system := t.TempDir()
	writeDesktopTestFile(t, filepath.Join(system, "editor.desktop"), "Name=System Editor\nExec=editor\n")
	writeDesktopTestFile(t, filepath.Join(user, "editor.desktop"), "Name=User Editor\nExec=editor\n")
	writeDesktopTestFile(t, filepath.Join(user, "nested", "hidden.desktop"), "Name=Hidden\nExec=hidden\nHidden=true\n")
	usage := &UsageStore{path: filepath.Join(t.TempDir(), "usage.json"), values: make(map[string]Usage)}
	catalog := &Catalog{dirs: []string{user, system}, locale: "C", usage: usage}
	if err := catalog.Refresh(); err != nil {
		t.Fatal(err)
	}
	entries := catalog.List()
	if len(entries) != 1 || entries[0].Name != "User Editor" {
		t.Fatalf("List() = %#v", entries)
	}
	if _, ok := catalog.Get("nested-hidden.desktop"); ok {
		t.Fatal("hidden entry should not be returned")
	}
}

func TestScoreEntryMatchesSearchFields(t *testing.T) {
	entry := Entry{Name: "Document Viewer", Comment: "Read documents", GenericName: "Reader", Command: []string{"evince"}, Keywords: []string{"pdf"}}
	if scoreEntry(entry, "document") <= scoreEntry(entry, "read") {
		t.Fatal("name matches should rank above description matches")
	}
	if scoreEntry(entry, "evince") == 0 || scoreEntry(entry, "pdf") == 0 {
		t.Fatal("command and keyword fields should be searchable")
	}
}

func TestUsageStorePersistsLegacyShape(t *testing.T) {
	path := filepath.Join(t.TempDir(), "usage.json")
	store := &UsageStore{path: path, values: make(map[string]Usage)}
	if err := store.Record("demo.desktop"); err != nil {
		t.Fatal(err)
	}
	reloaded := &UsageStore{path: path, values: make(map[string]Usage)}
	if err := reloaded.load(); err != nil {
		t.Fatal(err)
	}
	if got := reloaded.Snapshot()["demo.desktop"]; got.Count != 1 || got.LastUsed == 0 {
		t.Fatalf("persisted usage = %+v", got)
	}
}

func TestLaunchStartsNewSession(t *testing.T) {
	dir := t.TempDir()
	result := filepath.Join(dir, "session")
	t.Setenv("AXCTL_TEST_LAUNCH_RESULT", result)
	executable, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	const id = "session-test.desktop"
	catalog := &Catalog{
		entries: map[string]Entry{
			id: {ID: id, Exec: fmt.Sprintf("%q -test.run=^TestLaunchSessionHelper$", executable)},
		},
		usage: &UsageStore{path: filepath.Join(dir, "usage.json"), values: make(map[string]Usage)},
	}
	if err := catalog.Launch(id, "", nil); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(5 * time.Second)
	for {
		data, err := os.ReadFile(result)
		if err == nil {
			var pid, pgid, sid int
			if _, err := fmt.Sscan(string(data), &pid, &pgid, &sid); err != nil {
				t.Fatal(err)
			}
			if pid != pgid || pid != sid {
				t.Fatalf("launched process is not a session leader: PID %d, PGID %d, SID %d", pid, pgid, sid)
			}
			return
		}
		if !os.IsNotExist(err) {
			t.Fatal(err)
		}
		if time.Now().After(deadline) {
			t.Fatal("launched process did not report its session")
		}
		time.Sleep(10 * time.Millisecond)
	}
}

func TestLaunchSessionHelper(t *testing.T) {
	result := os.Getenv("AXCTL_TEST_LAUNCH_RESULT")
	if result == "" {
		t.Skip("only run by TestLaunchStartsNewSession")
	}
	sid, err := unix.Getsid(0)
	if err != nil {
		t.Fatal(err)
	}
	data := fmt.Appendf(nil, "%d %d %d\n", os.Getpid(), unix.Getpgrp(), sid)
	if err := os.WriteFile(result+".tmp", data, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(result+".tmp", result); err != nil {
		t.Fatal(err)
	}
}

func writeDesktopTestFile(t *testing.T, path, fields string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	contents := "[Desktop Entry]\nType=Application\n" + fields
	if err := os.WriteFile(path, []byte(contents), 0o600); err != nil {
		t.Fatal(err)
	}
}
