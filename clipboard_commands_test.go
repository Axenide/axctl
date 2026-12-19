package main

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"io"
	"net"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"
)

func TestClipboardCLIBinaryRoundTrip(t *testing.T) {
	payload := []byte{0, 0xff, '\r', '\n', 0x80}
	encoded := base64.StdEncoding.EncodeToString(payload)
	for _, tc := range []struct {
		name, method string
		args         []string
		params       map[string]any
		input, want  []byte
		result       any
	}{
		{"copy", "Clipboard.Copy", []string{"copy", "--mime", "image/png"},
			map[string]any{"mimeType": "image/png", "data": encoded}, payload, nil, true},
		{"paste", "Clipboard.Paste", []string{"paste", "--mime", "image/png", "--id", "123"},
			map[string]any{"mimeType": "image/png", "id": "123"}, nil, payload,
			map[string]string{"mimeType": "image/png", "data": encoded}},
		{"empty copy", "Clipboard.Copy", []string{"copy"},
			map[string]any{"mimeType": "text/plain;charset=utf-8", "data": ""}, nil, nil, true},
		{"empty paste", "Clipboard.Paste", []string{"paste"}, map[string]any{}, nil, nil,
			map[string]string{"mimeType": "text/plain;charset=utf-8", "data": ""}},
		{"restore", "Clipboard.Restore", []string{"restore", "123"}, map[string]any{"id": "123"}, nil, nil, true},
		{"clear", "Clipboard.Clear", []string{"clear"}, map[string]any{}, nil, nil, true},
		{"types", "Clipboard.Types", []string{"types"}, map[string]any{}, nil,
			[]byte("[\n  \"image/png\",\n  \"text/plain\"\n]\n"), []string{"image/png", "text/plain"}},
		{"history", "Clipboard.History", []string{"history"}, map[string]any{}, nil,
			[]byte("[\n  {\n    \"id\": \"123\"\n  }\n]\n"), []map[string]string{{"id": "123"}}},
		{"history list", "Clipboard.History", []string{"history", "list"}, map[string]any{}, nil, []byte("[]\n"), []any{}},
		{"history clear", "Clipboard.HistoryClear", []string{"history", "clear"}, map[string]any{}, nil, nil, true},
		{"history delete", "Clipboard.HistoryDelete", []string{"history", "delete", "123"}, map[string]any{"id": "123"}, nil, nil, true},
		{"history move", "Clipboard.HistoryMove", []string{"history", "move", "123", "2"}, map[string]any{"id": "123", "position": float64(2)}, nil, nil, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "clipboard.sock")
			t.Setenv("AXCTL_SOCKET", path)
			listener, err := net.Listen("unix", path)
			if err != nil {
				t.Fatal(err)
			}
			defer listener.Close()
			type request struct {
				ID     int            `json:"id"`
				Method string         `json:"method"`
				Params map[string]any `json:"params"`
			}
			var received request
			done := make(chan error, 1)
			go func() {
				conn, err := listener.Accept()
				if err != nil {
					done <- err
					return
				}
				defer conn.Close()
				if err := conn.SetDeadline(time.Now().Add(5 * time.Second)); err != nil {
					done <- err
					return
				}
				if err := json.NewDecoder(conn).Decode(&received); err != nil {
					done <- err
					return
				}
				done <- json.NewEncoder(conn).Encode(map[string]any{"id": received.ID, "result": tc.result})
			}()
			var stdout, stderr bytes.Buffer
			if code := runClipboardCLI(tc.args, bytes.NewReader(tc.input), &stdout, &stderr); code != 0 {
				t.Fatalf("exit %d: %s", code, &stderr)
			}
			if err := <-done; err != nil {
				t.Fatal(err)
			}
			want := request{ID: 1, Method: tc.method, Params: tc.params}
			if !reflect.DeepEqual(received, want) {
				t.Fatalf("request = %#v; want %#v", received, want)
			}
			if !bytes.Equal(stdout.Bytes(), tc.want) || stderr.Len() != 0 {
				t.Fatalf("stdout = %q, stderr = %q; want stdout %q and no stderr", &stdout, &stderr, tc.want)
			}
		})
	}
}

func TestClipboardCLIArgumentsAndLimit(t *testing.T) {
	t.Setenv("AXCTL_SOCKET", filepath.Join(t.TempDir(), "absent.sock"))
	for _, args := range [][]string{
		{"copy", "--mime"}, {"copy", "--id", "123"}, {"copy", "payload"},
		{"paste", "--id", "--mime"}, {"paste", "--id", "a", "--id", "b"},
		{"restore"}, {"restore", "a", "b"}, {"history", "extra"}, {"status", "--mime", "text/plain"},
		{"clear", "extra"}, {"types", "extra"},
		{"history", "clear", "extra"}, {"history", "delete"}, {"history", "move", "id", "0"},
		{"history", "move", "id", "abc"}, {"history", "move", "id"},
	} {
		var stdout, stderr bytes.Buffer
		if code := runClipboardCLI(args, nil, &stdout, &stderr); code != 2 || stdout.Len() != 0 || stderr.Len() == 0 {
			t.Errorf("%v: exit %d, stdout %q, stderr %q", args, code, &stdout, &stderr)
		}
	}
	var stdout, stderr bytes.Buffer
	if code := runClipboardCLI([]string{"--help"}, nil, &stdout, &stderr); code != 0 || stderr.Len() != 0 ||
		!strings.Contains(stdout.String(), "Clear only the active selection; leave history intact") ||
		!strings.Contains(stdout.String(), "List active selection MIME types as a JSON array") {
		t.Fatalf("help: exit %d, stdout %q, stderr %q", code, &stdout, &stderr)
	}
	stdout.Reset()
	input := bytes.NewReader(make([]byte, clipboardCopyLimit+2))
	if code := runClipboardCLI([]string{"copy"}, input, &stdout, &stderr); code != 1 ||
		stdout.Len() != 0 || !strings.Contains(stderr.String(), "stdin exceeds 16 MiB") || input.Len() != 1 {
		t.Fatalf("oversize: exit %d, stdout %q, stderr %q, remaining %d", code, &stdout, &stderr, input.Len())
	}
	stderr.Reset()
	input.Reset(make([]byte, clipboardCopyLimit))
	if code := runClipboardCLI([]string{"copy"}, input, io.Discard, &stderr); code != 1 ||
		!strings.Contains(stderr.String(), "connecting to daemon") || input.Len() != 0 {
		t.Fatalf("exact limit: exit %d, stderr %q, remaining %d", code, &stderr, input.Len())
	}
}
