package network

import (
	"context"
	"net"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

type fakeWPA struct {
	conn *net.UnixConn
	sent []string
	nets []wpaNetwork
}

func startFakeWPA(t *testing.T, controlDir string) *fakeWPA {
	t.Helper()
	sockPath := filepath.Join(controlDir, "wlan0")
	addr, err := net.ResolveUnixAddr("unixgram", sockPath)
	if err != nil {
		t.Fatal(err)
	}
	conn, err := net.ListenUnixgram("unixgram", addr)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	f := &fakeWPA{conn: conn}
	go f.serve()
	return f
}

func (f *fakeWPA) serve() {
	buf := make([]byte, 4096)
	for {
		n, addr, err := f.conn.ReadFromUnix(buf)
		if err != nil {
			return
		}
		cmd := string(buf[:n])
		f.sent = append(f.sent, cmd)
		var resp string
		switch {
		case cmd == "STATUS":
			resp = "wpa_state=COMPLETED\nssid=Home\nbssid=11:22:33:44:55:66\nfreq=2437\nip_address=192.168.1.10\n"
		case cmd == "LIST_NETWORKS":
			var b strings.Builder
			b.WriteString("network id / ssid / bssid / flags\n")
			for _, n := range f.nets {
				b.WriteString(n.ID + " " + n.SSID + " " + n.BSSID + " " + n.Flags + "\n")
			}
			resp = b.String()
		case cmd == "SCAN_RESULTS":
			resp = "bssid / frequency / signal level / flags / ssid\n11:22:33:44:55:66\t2437\t-50\t[WPA2-PSK-CCMP][ESS]\tHome\n"
		case cmd == "ADD_NETWORK":
			resp = "0"
		case strings.HasPrefix(cmd, "SET_NETWORK"), strings.HasPrefix(cmd, "SELECT_NETWORK"),
			strings.HasPrefix(cmd, "DISCONNECT"), strings.HasPrefix(cmd, "REMOVE_NETWORK"),
			strings.HasPrefix(cmd, "ENABLE_NETWORK"), cmd == "SCAN":
			resp = "OK"
		default:
			resp = "FAIL"
		}
		_, _ = f.conn.WriteToUnix([]byte(resp), addr)
	}
}

func TestWPABackendOverCtrlSocket(t *testing.T) {
	controlDir := t.TempDir()
	runtimeDir := t.TempDir()
	fake := startFakeWPA(t, controlDir)
	b := NewWPASupplicantBackend(WPAOptions{ControlDir: controlDir, RuntimeDir: runtimeDir})
	// Remove stale local sockets if any leak names
	_ = os.Remove(filepath.Join(runtimeDir, "unused"))
	ctx := context.Background()
	devs, err := b.ListDevices(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(devs) != 1 || devs[0].Name != "wlan0" || !devs[0].Connected || devs[0].SSID != "Home" {
		t.Fatalf("devices=%+v", devs)
	}
	aps, err := b.AccessPoints(ctx, devs[0], false)
	if err != nil {
		t.Fatal(err)
	}
	if len(aps) != 1 || aps[0].SSID != "Home" || aps[0].Security != "wpa2-psk" {
		t.Fatalf("aps=%+v", aps)
	}
	if err := b.ConnectWifi(ctx, devs[0], ConnectRequest{SSID: "Home", Password: "secret123"}); err != nil {
		t.Fatal(err)
	}
	joined := strings.Join(fake.sent, "\n")
	if !strings.Contains(joined, "ADD_NETWORK") || !strings.Contains(joined, "SELECT_NETWORK 0") {
		t.Fatalf("unexpected wpa commands: %v", fake.sent)
	}
}
