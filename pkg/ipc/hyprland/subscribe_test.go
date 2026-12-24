package hyprland

import (
	"fmt"
	"net"
	"os"
	"path/filepath"
	"sync/atomic"
	"testing"
	"time"

	"axctl/pkg/ipc"
)

func TestParseSocket2LineMappings(t *testing.T) {
	h := &Hyprland{}
	tests := []struct {
		name            string
		line            string
		wantType        ipc.EventType
		wantWindowID    string
		wantTitle       string
		wantAppID       string
		wantWorkspaceID string
		wantWorkspace   string
		wantMonitorID   string
		wantAction      string
	}{
		{name: "pin", line: "pin>>abc123", wantType: ipc.EventCacheRefreshed},
		{name: "togglegroup", line: "togglegroup>>abc123", wantType: ipc.EventCacheRefreshed},
		{name: "openlayer", line: "openlayer>>layer1", wantType: ipc.EventCacheRefreshed},
		{name: "moveworkspacev2", line: "moveworkspacev2>>2,work", wantType: ipc.EventCacheRefreshed},
		{name: "createworkspace", line: "createworkspace>>3", wantType: ipc.EventCacheRefreshed},
		{name: "minimized", line: "minimized>>abc123,1", wantType: ipc.EventCacheRefreshed},
		{name: "kill", line: "kill>>abc123", wantType: ipc.EventWindowClosed, wantWindowID: "0xabc123"},
		{name: "windowtitlev2", line: "windowtitlev2>>abc123,Title, with comma", wantType: ipc.EventWindowTitleChanged, wantWindowID: "0xabc123", wantTitle: "Title, with comma"},
		{name: "movewindowv2", line: "movewindowv2>>abc123,3", wantType: ipc.EventWindowMoved, wantWindowID: "0xabc123", wantWorkspaceID: "3"},
		{name: "workspacev2", line: "workspacev2>>2,work", wantType: ipc.EventWorkspaceChanged, wantWorkspace: "work"},
		{name: "monitoraddedv2", line: "monitoraddedv2>>1,DP-1", wantType: ipc.EventMonitorChanged, wantMonitorID: "DP-1", wantAction: "added"},
		{name: "openwindow", line: "openwindow>>abc123,2,kitty,Terminal", wantType: ipc.EventWindowCreated, wantWindowID: "0xabc123", wantTitle: "Terminal", wantAppID: "kitty", wantWorkspaceID: "2"},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got := h.parseSocket2Line(tt.line)
			if got.Timestamp == 0 {
				t.Fatalf("parseSocket2Line(%q) Timestamp = 0, want set", tt.line)
			}
			if got.Type != tt.wantType {
				t.Fatalf("parseSocket2Line(%q) Type = %q, want %q", tt.line, got.Type, tt.wantType)
			}
			if got.WindowID != tt.wantWindowID {
				t.Fatalf("parseSocket2Line(%q) WindowID = %q, want %q", tt.line, got.WindowID, tt.wantWindowID)
			}
			if got.Title != tt.wantTitle {
				t.Fatalf("parseSocket2Line(%q) Title = %q, want %q", tt.line, got.Title, tt.wantTitle)
			}
			if got.AppID != tt.wantAppID {
				t.Fatalf("parseSocket2Line(%q) AppID = %q, want %q", tt.line, got.AppID, tt.wantAppID)
			}
			if got.WorkspaceID != tt.wantWorkspaceID {
				t.Fatalf("parseSocket2Line(%q) WorkspaceID = %q, want %q", tt.line, got.WorkspaceID, tt.wantWorkspaceID)
			}
			if got.WorkspaceName != tt.wantWorkspace {
				t.Fatalf("parseSocket2Line(%q) WorkspaceName = %q, want %q", tt.line, got.WorkspaceName, tt.wantWorkspace)
			}
			if got.MonitorID != tt.wantMonitorID {
				t.Fatalf("parseSocket2Line(%q) MonitorID = %q, want %q", tt.line, got.MonitorID, tt.wantMonitorID)
			}
			if got.Action != tt.wantAction {
				t.Fatalf("parseSocket2Line(%q) Action = %q, want %q", tt.line, got.Action, tt.wantAction)
			}
		})
	}
}

func TestGeometryDiffEvents(t *testing.T) {
	base := ipc.Window{ID: "0x1", X: 0, Y: 0, Width: 800, Height: 600, WorkspaceID: "1", Title: "term"}
	other := ipc.Window{ID: "0x2", X: 100, Y: 100, Width: 400, Height: 300, WorkspaceID: "1", Title: "edit"}
	tests := []struct {
		name   string
		prev   []ipc.Window
		curr   []ipc.Window
		want   int
		wantID string
		wantX  int
	}{
		{name: "unchanged", prev: []ipc.Window{base}, curr: []ipc.Window{base}, want: 0},
		{name: "moved", prev: []ipc.Window{base}, curr: []ipc.Window{{ID: "0x1", X: 100, Y: 0, Width: 800, Height: 600, WorkspaceID: "1", Title: "term"}}, want: 1, wantID: "0x1", wantX: 100},
		{name: "resized", prev: []ipc.Window{base}, curr: []ipc.Window{{ID: "0x1", X: 0, Y: 0, Width: 1024, Height: 600, WorkspaceID: "1", Title: "term"}}, want: 1, wantID: "0x1", wantX: 0},
		{name: "workspace change", prev: []ipc.Window{base}, curr: []ipc.Window{{ID: "0x1", X: 0, Y: 0, Width: 800, Height: 600, WorkspaceID: "2", Title: "term"}}, want: 1, wantID: "0x1", wantX: 0},
		{name: "new window", prev: []ipc.Window{base}, curr: []ipc.Window{base, other}, want: 1, wantID: "0x2", wantX: 100},
		{name: "removed window", prev: []ipc.Window{base, other}, curr: []ipc.Window{base}, want: 0},
		{name: "multiple changes", prev: []ipc.Window{base, other}, curr: []ipc.Window{
			{ID: "0x1", X: 10, Y: 0, Width: 800, Height: 600, WorkspaceID: "1", Title: "term"},
			{ID: "0x2", X: 100, Y: 200, Width: 400, Height: 300, WorkspaceID: "1", Title: "edit"},
		}, want: 2, wantID: "0x1", wantX: 10},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got := geometryDiffEvents(tt.prev, tt.curr)
			if len(got) != tt.want {
				t.Fatalf("geometryDiffEvents() len = %d, want %d (%+v)", len(got), tt.want, got)
			}
			if tt.want == 0 {
				return
			}
			if got[0].Type != ipc.EventWindowGeometryChanged {
				t.Fatalf("geometryDiffEvents()[0] Type = %q, want %q", got[0].Type, ipc.EventWindowGeometryChanged)
			}
			if got[0].Timestamp == 0 {
				t.Fatalf("geometryDiffEvents()[0] Timestamp = 0, want set")
			}
			if got[0].WindowID != tt.wantID {
				t.Fatalf("geometryDiffEvents()[0] WindowID = %q, want %q", got[0].WindowID, tt.wantID)
			}
			if got[0].Window == nil {
				t.Fatalf("geometryDiffEvents()[0] Window = nil, want window")
			}
			if got[0].Window.X != tt.wantX {
				t.Fatalf("geometryDiffEvents()[0] Window.X = %d, want %d", got[0].Window.X, tt.wantX)
			}
		})
	}
}

func TestSubscribePollerEmitsGeometryChange(t *testing.T) {
	runtimeDir := t.TempDir()
	socketDir := filepath.Join(runtimeDir, "hypr", "test")
	if err := os.MkdirAll(socketDir, 0o755); err != nil {
		t.Fatalf("MkdirAll() error = %v", err)
	}
	t.Setenv("XDG_RUNTIME_DIR", runtimeDir)

	clientsAt := func(x int) string {
		return fmt.Sprintf(`[{"address":"0xabc","title":"t","class":"kitty","floating":true,"monitor":0,"at":[%d,10],"size":[100,50],"workspace":{"id":1,"address":""}}]`, x)
	}
	var clientsCalls atomic.Int32
	sock1, err := net.Listen("unix", filepath.Join(socketDir, ".socket.sock"))
	if err != nil {
		t.Fatalf("Listen(.socket.sock) error = %v", err)
	}
	defer sock1.Close()
	go func() {
		for {
			conn, err := sock1.Accept()
			if err != nil {
				return
			}
			go func(conn net.Conn) {
				defer conn.Close()
				buf := make([]byte, 4096)
				n, err := conn.Read(buf)
				if err != nil {
					return
				}
				switch string(buf[:n]) {
				case "j/version":
					_, _ = conn.Write([]byte(`{"version":"0.55.0"}`))
				case "j/clients":
					x := 10
					if clientsCalls.Add(1) > 1 {
						x = 50
					}
					_, _ = conn.Write([]byte(clientsAt(x)))
				default:
					_, _ = conn.Write([]byte("ok"))
				}
			}(conn)
		}
	}()

	sock2, err := net.Listen("unix", filepath.Join(socketDir, ".socket2.sock"))
	if err != nil {
		t.Fatalf("Listen(.socket2.sock) error = %v", err)
	}
	defer sock2.Close()
	serverConnCh := make(chan net.Conn, 1)
	go func() {
		conn, err := sock2.Accept()
		if err != nil {
			return
		}
		serverConnCh <- conn
	}()

	h := &Hyprland{signature: "test"}
	events, err := h.Subscribe()
	if err != nil {
		t.Fatalf("Subscribe() error = %v", err)
	}
	serverConn := <-serverConnCh
	defer serverConn.Close()
	if _, err := serverConn.Write([]byte("pin>>abc,1\n")); err != nil {
		t.Fatalf("write pin line error = %v", err)
	}

	sawPin, sawGeometry := false, false
	deadline := time.After(4 * time.Second)
	for !sawPin || !sawGeometry {
		select {
		case ev, ok := <-events:
			if !ok {
				t.Fatalf("events closed early: sawPin=%v sawGeometry=%v", sawPin, sawGeometry)
			}
			switch ev.Type {
			case ipc.EventCacheRefreshed:
				sawPin = true
			case ipc.EventWindowGeometryChanged:
				if ev.Window == nil || ev.Window.X != 50 || ev.ResolvedWindowID() != "0xabc" {
					t.Fatalf("geometry event = %+v (window %+v), want id 0xabc X=50", ev, ev.Window)
				}
				sawGeometry = true
			}
		case <-deadline:
			t.Fatalf("timeout: sawPin=%v sawGeometry=%v", sawPin, sawGeometry)
		}
	}

	// Closing the socket2 connection must close the event channel.
	_ = serverConn.Close()
	closeDeadline := time.After(2 * time.Second)
	for {
		select {
		case _, ok := <-events:
			if !ok {
				return
			}
		case <-closeDeadline:
			t.Fatal("events channel stayed open after socket2 close")
		}
	}
}
