package ipc

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestLogicalSizeFromPhysical(t *testing.T) {
	tests := []struct {
		name  string
		w, h  int
		scale float64
		wantW int
		wantH int
	}{
		{name: "scale 2", w: 2880, h: 1800, scale: 2, wantW: 1440, wantH: 900},
		{name: "scale 1.25", w: 1920, h: 1080, scale: 1.25, wantW: 1536, wantH: 864},
		{name: "scale 1", w: 1920, h: 1080, scale: 1, wantW: 1920, wantH: 1080},
		{name: "zero scale falls back to identity", w: 1920, h: 1080, scale: 0, wantW: 1920, wantH: 1080},
		{name: "negative scale falls back to identity", w: 1920, h: 1080, scale: -1, wantW: 1920, wantH: 1080},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			gotW, gotH := LogicalSizeFromPhysical(tt.w, tt.h, tt.scale)
			if gotW != tt.wantW || gotH != tt.wantH {
				t.Fatalf("LogicalSizeFromPhysical(%d, %d, %v) = %d, %d; want %d, %d",
					tt.w, tt.h, tt.scale, gotW, gotH, tt.wantW, tt.wantH)
			}
		})
	}
}

func TestAppearanceKeyRoundTripForGeneratedConfig(t *testing.T) {
	appearance := ConfigAppearance{}
	values := map[string]interface{}{
		"border.rounding":    8,
		"shadow.enabled":     true,
		"shadow.size":        12,
		"shadow.color":       "#000000aa",
		"animations.enabled": false,
	}
	for key, value := range values {
		if !SetAppearanceKey(&appearance, key, value) {
			t.Fatalf("SetAppearanceKey(%q) rejected value %v", key, value)
		}
		got, ok := GetAppearanceKey(&appearance, key)
		if !ok || got != value {
			t.Fatalf("GetAppearanceKey(%q) = %#v, %v; want %#v", key, got, ok, value)
		}
	}
}

func TestEventFillTypedFromPayload(t *testing.T) {
	open := true
	e := Event{Payload: map[string]interface{}{"address": "0x1", "title": "T", "floating": true, "is_open": open}}
	e.FillTypedFromPayload()
	if e.ResolvedWindowID() != "0x1" || e.WindowID != "0x1" {
		t.Fatalf("window id = %q/%q", e.WindowID, e.ResolvedWindowID())
	}
	if e.ResolvedTitle() != "T" {
		t.Fatalf("title = %q", e.ResolvedTitle())
	}
	if v, ok := e.FloatingValue(); !ok || !v {
		t.Fatalf("floating = %v,%v", v, ok)
	}
	if v, ok := e.OverviewOpenValue(); !ok || !v {
		t.Fatalf("overview = %v,%v", v, ok)
	}
}

func TestEventResolvedWindowIDFromIntPayloadAndWindow(t *testing.T) {
	e := Event{Payload: map[string]interface{}{"id": 42}}
	if got := e.ResolvedWindowID(); got != "42" {
		t.Fatalf("int id: got %q", got)
	}
	w := Event{Window: &Window{ID: "w1", Title: "Win"}}
	if got := w.ResolvedWindowID(); got != "w1" {
		t.Fatalf("window id: got %q", got)
	}
	if got := w.ResolvedTitle(); got != "Win" {
		t.Fatalf("window title: got %q", got)
	}
}

func TestWindowTypedFieldsJSON(t *testing.T) {
	w := Window{ID: "1", MonitorID: "DP-1", PID: 42, IsUrgent: true, X: 10, Y: 20, Width: 800, Height: 600,
		Metadata: map[string]interface{}{"monitor_id": "DP-1"}}
	b, err := json.Marshal(w)
	if err != nil {
		t.Fatal(err)
	}
	s := string(b)
	for _, want := range []string{`"monitor_id":"DP-1"`, `"pid":42`, `"is_urgent":true`, `"width":800`, `"metadata":{"monitor_id":"DP-1"}`} {
		if !strings.Contains(s, want) {
			t.Fatalf("missing %s in %s", want, s)
		}
	}
	// Zero values stay out of the wire (omitempty), preserving old dumps.
	empty, _ := json.Marshal(Window{ID: "2"})
	if strings.Contains(string(empty), `"pid"`) || strings.Contains(string(empty), `"monitor_id"`) {
		t.Fatalf("zero typed fields leaked into JSON: %s", empty)
	}
}
