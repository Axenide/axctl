// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import (
	"bytes"
	"os"
	"path/filepath"
	"reflect"
	"testing"
)

func TestParseServers(t *testing.T) {
	id := machineID()

	got := parseServers("unix:/a/native /b/native tcp:host tcp4:1.2.3.4:5000 tcp6:[::1] other:99 {nope}/skipped {" + id + "}/mine {broken /c unix:")
	want := []address{
		{"unix", "/a/native"},
		{"unix", "/b/native"},
		{"tcp", "host:4713"},
		{"tcp4", "1.2.3.4:5000"},
		{"tcp6", "[::1]:4713"},
		{"tcp", "other:99"},
		{"unix", "/mine"},
		{"unix", "/c"},
	}

	if !reflect.DeepEqual(got, want) {
		t.Errorf("servers\n got %v\nwant %v", got, want)
	}
}

func clearEnv(t *testing.T) string {
	t.Helper()

	dir := t.TempDir()

	for _, k := range []string{"PULSE_SERVER", "PULSE_SINK", "PULSE_SOURCE", "PULSE_COOKIE", "PULSE_CLIENTCONFIG",
		"PULSE_CONFIG_PATH", "PULSE_RUNTIME_PATH", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR"} {
		t.Setenv(k, "")
	}

	t.Setenv("HOME", dir)

	return dir
}

func TestClientConf(t *testing.T) {
	dir := clearEnv(t)

	conf := filepath.Join(dir, "client.conf")
	if err := os.WriteFile(conf, []byte("; comment\n# comment\ndefault-server = unix:/x\ndefault-sink=s1\ncookie-file = /k\nautospawn = no\n"), 0o644); err != nil {
		t.Fatal(err)
	}

	if err := os.Mkdir(conf+".d", 0o755); err != nil {
		t.Fatal(err)
	}

	if err := os.WriteFile(filepath.Join(conf+".d", "10-a.conf"), []byte("default-sink = s2\n"), 0o644); err != nil {
		t.Fatal(err)
	}

	t.Setenv("PULSE_CLIENTCONFIG", conf)

	c := loadConf()
	if c.defaultServer != "unix:/x" || c.defaultSink != "s2" || c.cookieFile != "/k" {
		t.Errorf("conf %+v", c)
	}

	t.Setenv("PULSE_SERVER", "tcp:h")
	t.Setenv("PULSE_SOURCE", "src")

	c = loadConf()
	if c.defaultServer != "tcp:h" || c.defaultSource != "src" {
		t.Errorf("env overrides %+v", c)
	}

	addrs, _ := servers("")
	if !reflect.DeepEqual(addrs, []address{{"tcp", "h:4713"}}) {
		t.Errorf("servers %v", addrs)
	}

	addrs, _ = servers("/explicit")
	if !reflect.DeepEqual(addrs, []address{{"unix", "/explicit"}}) {
		t.Errorf("explicit servers %v", addrs)
	}
}

func TestCookie(t *testing.T) {
	dir := clearEnv(t)

	if got := loadCookie(clientConf{}); !bytes.Equal(got, make([]byte, cookieSize)) {
		t.Fatalf("missing cookie: % x", got[:8])
	}

	write := func(path string, b byte, n int) {
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}

		if err := os.WriteFile(path, bytes.Repeat([]byte{b}, n), 0o600); err != nil {
			t.Fatal(err)
		}
	}

	write(filepath.Join(dir, ".pulse-cookie"), 1, cookieSize)
	write(filepath.Join(dir, ".config", "pulse", "cookie"), 2, cookieSize)
	write(filepath.Join(dir, "short"), 3, 10)
	write(filepath.Join(dir, "env"), 4, cookieSize)

	if got := loadCookie(clientConf{}); got[0] != 2 {
		t.Errorf("config cookie: %d", got[0])
	}

	if got := loadCookie(clientConf{cookieFile: filepath.Join(dir, "short")}); got[0] != 2 {
		t.Errorf("short cookie used: %d", got[0])
	}

	t.Setenv("PULSE_COOKIE", filepath.Join(dir, "env"))

	if got := loadCookie(clientConf{}); got[0] != 4 || len(got) != cookieSize {
		t.Errorf("PULSE_COOKIE: %d, %d bytes", got[0], len(got))
	}
}

func TestDefaultServers(t *testing.T) {
	dir := clearEnv(t)

	t.Setenv("XDG_RUNTIME_DIR", dir)

	got := defaultServers()
	if len(got) < 2 || got[0] != (address{"unix", filepath.Join(dir, "pulse", "native")}) || got[len(got)-1] != (address{"unix", "/var/run/pulse/native"}) {
		t.Errorf("default servers %v", got)
	}

	t.Setenv("PULSE_RUNTIME_PATH", "/rt")

	if got := defaultServers(); got[0] != (address{"unix", filepath.Join("/rt", "native")}) {
		t.Errorf("PULSE_RUNTIME_PATH servers %v", got)
	}
}
