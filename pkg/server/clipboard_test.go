package server

import (
	"context"
	"encoding/json"
	"maps"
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
