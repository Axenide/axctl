package server

import (
	"context"
	"encoding/json"
	"maps"
	"path/filepath"
	"reflect"
	"testing"
	"time"

	"axctl/pkg/clipboard"
)

type testSelection struct{ formats map[string][]byte }

func (s *testSelection) Copy(_ context.Context, formats map[string][]byte) error {
	s.formats = maps.Clone(formats)
	return nil
}

func (s *testSelection) Snapshot() map[string][]byte { return maps.Clone(s.formats) }
func (s *testSelection) Types() []string             { return clipboardTypes(s.formats) }
func (*testSelection) Err() error                    { return nil }
func (*testSelection) Close() error                  { return nil }

type testClipboardHistory struct {
	locked bool
}

func (h *testClipboardHistory) List(context.Context) ([]clipboard.Entry, error) {
	if h.locked {
		return nil, clipboard.ErrKeyringLocked
	}
	return []clipboard.Entry{}, nil
}

func (h *testClipboardHistory) Read(context.Context, string) (map[string][]byte, error) {
	if h.locked {
		return nil, clipboard.ErrKeyringLocked
	}
	return map[string][]byte{"text/plain": []byte("old"), "application/octet-stream": {0, 255}}, nil
}

func (*testClipboardHistory) Add(context.Context, map[string][]byte, time.Time) error { return nil }
func (*testClipboardHistory) Clear(context.Context) error                             { return nil }
func (*testClipboardHistory) Delete(context.Context, string) error                    { return nil }
func (*testClipboardHistory) Move(context.Context, string, int) error                 { return nil }
func (*testClipboardHistory) Close() error                                            { return nil }

func TestClipboardRPCWithoutCompositor(t *testing.T) {
	s := &Server{
		servicesCtx: t.Context(),
		clipboard:   &clipboardService{selection: &testSelection{}, history: &testClipboardHistory{}},
	}
	encoder, decoder := connectMediaTestRPC(t, s)
	for _, test := range []struct {
		action string
		params string
		result string
	}{
		{"Types", "{}", "[]"},
		{"Copy", `{"mimeType":"application/octet-stream","data":"AP8="}`, "true"},
		{"Paste", "{}", `{"data":"AP8=","mimeType":"application/octet-stream"}`},
		{"Paste", `{"id":"history-item"}`, `{"data":"b2xk","mimeType":"text/plain"}`},
		{"Types", "{}", `["application/octet-stream"]`},
		{"Restore", `{"id":"history-item"}`, "true"},
		{"Types", "{}", `["application/octet-stream","text/plain"]`},
		{"Paste", `{"mimeType":"application/octet-stream"}`, `{"data":"AP8=","mimeType":"application/octet-stream"}`},
		{"Clear", "{}", "true"},
		{"Types", "{}", "[]"},
		{"History", "{}", "[]"},
		{"Copy", `{"mimeType":"text/plain","data":""}`, "true"},
		{"Paste", "{}", `{"data":"","mimeType":"text/plain"}`},
	} {
		if err := encoder.Encode(Request{ID: 1, Method: "Clipboard." + test.action, Params: json.RawMessage(test.params)}); err != nil {
			t.Fatal(err)
		}
		var response struct {
			Result json.RawMessage
			Error  string
		}
		if err := decoder.Decode(&response); err != nil {
			t.Fatal(err)
		}
		if response.Error != "" || string(response.Result) != test.result {
			t.Fatalf("%s %s: result %s, error %q; expected %s", test.action, test.params, response.Result, response.Error, test.result)
		}
	}
}

func TestClipboardKeyringLockedDoesNotBlockSelection(t *testing.T) {
	s := &Server{
		servicesCtx: t.Context(),
		clipboard:   &clipboardService{selection: &testSelection{}, history: &testClipboardHistory{locked: true}},
	}
	if _, err := s.handleClipboard("Copy", json.RawMessage(`{"mimeType":"text/plain","data":"aGk="}`)); err != nil {
		t.Fatal(err)
	}
	result, err := s.handleClipboard("Paste", nil)
	if want := map[string]string{"mimeType": "text/plain", "data": "aGk="}; err != nil || !reflect.DeepEqual(result, want) {
		t.Fatalf("paste: %v, error %v; expected %v", result, err, want)
	}
	if got := s.clipboardStatus(t.Context()); got["available"] != true || got["history"] != "locked" {
		t.Fatalf("clipboard status = %#v", got)
	}
}

func TestClipboardHistorySkipsSensitiveFormats(t *testing.T) {
	service := &clipboardService{captures: make(chan clipboardCapture, 3)}
	for _, hint := range []string{"x-kde-passwordManagerHint", "APPLICATION/X-KDE-PASSWORDMANAGERHINT"} {
		service.record(map[string][]byte{"text/plain": []byte("password"), hint: nil})
	}
	service.record(map[string][]byte{"text/plain": []byte("ordinary")})
	if len(service.captures) != 1 || string((<-service.captures).formats["text/plain"]) != "ordinary" {
		t.Fatal("a password-marked selection was queued for history")
	}
}

func TestClipboardHistoryMutationsLeaveSelectionIntact(t *testing.T) {
	history, err := clipboard.OpenHistory(filepath.Join(t.TempDir(), "history"), func(context.Context, bool) ([]byte, error) {
		return make([]byte, 32), nil
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = history.Close() })
	ctx := t.Context()
	if err := history.Add(ctx, map[string][]byte{"text/plain": []byte("first")}, time.Unix(100, 0)); err != nil {
		t.Fatal(err)
	}
	if err := history.Add(ctx, map[string][]byte{"text/plain": []byte("second")}, time.Unix(200, 0)); err != nil {
		t.Fatal(err)
	}
	initial, err := history.List(ctx)
	if err != nil || len(initial) != 2 {
		t.Fatalf("initial history = %v, %v", initial, err)
	}
	selection := &testSelection{formats: map[string][]byte{"text/plain": []byte("active")}}
	s := &Server{servicesCtx: ctx, clipboard: &clipboardService{selection: selection, history: history}}
	encoder, decoder := connectMediaTestRPC(t, s)
	call := func(action string, params map[string]any, wantError bool) json.RawMessage {
		t.Helper()
		raw, err := json.Marshal(params)
		if err != nil {
			t.Fatal(err)
		}
		if err := encoder.Encode(Request{ID: 1, Method: "Clipboard." + action, Params: raw}); err != nil {
			t.Fatal(err)
		}
		var response struct {
			Result json.RawMessage
			Error  string
		}
		if err := decoder.Decode(&response); err != nil {
			t.Fatal(err)
		}
		if (response.Error != "") != wantError {
			t.Fatalf("%s: unexpected error result %q", action, response.Error)
		}
		return response.Result
	}
	call("HistoryMove", map[string]any{"id": initial[1].ID, "position": "1"}, true)
	call("HistoryMove", map[string]any{"id": initial[1].ID}, true)
	if got := string(call("HistoryMove", map[string]any{"id": initial[1].ID, "position": 1}, false)); got != "true" {
		t.Fatalf("move response = %s", got)
	}
	moved, err := history.List(ctx)
	if err != nil || !reflect.DeepEqual(moved, []clipboard.Entry{initial[1], initial[0]}) {
		t.Fatalf("moved history = %v, %v", moved, err)
	}
	if got := string(call("HistoryDelete", map[string]any{"id": initial[0].ID}, false)); got != "true" {
		t.Fatalf("delete response = %s", got)
	}
	call("Paste", map[string]any{"id": initial[0].ID}, true)
	stale := clipboardCapture{formats: selection.Snapshot(), epoch: s.clipboard.historyEpoch.Load()}
	if got := string(call("HistoryClear", nil, false)); got != "true" {
		t.Fatalf("clear response = %s", got)
	}
	s.clipboard.archive(ctx, stale)
	if got := string(call("History", nil, false)); got != "[]" {
		t.Fatalf("history after clearing = %s", got)
	}
	if got := string(call("Paste", nil, false)); got != `{"data":"YWN0aXZl","mimeType":"text/plain"}` {
		t.Fatalf("active selection changed: %s", got)
	}
}
