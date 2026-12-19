package main

import (
	"bytes"
	"encoding/json"
	"net"
	"net/url"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestMediaCLI(t *testing.T) {
	path := filepath.Join(t.TempDir(), "media.sock")
	t.Setenv("AXCTL_SOCKET", path)
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: path, Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	if err := listener.SetDeadline(time.Now().Add(3 * time.Second)); err != nil {
		t.Fatal(err)
	}

	type rpcRequest struct {
		Method string
		Params map[string]any
	}
	requests := make(chan rpcRequest, 1)
	errs := make(chan error, 1)
	go func() {
		conn, err := listener.AcceptUnix()
		if err != nil {
			errs <- err
			return
		}
		defer conn.Close()
		if err := conn.SetDeadline(time.Now().Add(3 * time.Second)); err != nil {
			errs <- err
			return
		}
		var req rpcRequest
		if err := json.NewDecoder(conn).Decode(&req); err != nil {
			errs <- err
			return
		}
		requests <- req
		_, err = conn.Write([]byte(`{"id":1,"result":[{"player":"demo.instance1","result":9007199254740993}]}` + "\n"))
		errs <- err
	}()

	var stdout, stderr bytes.Buffer
	status := runMediaCLI([]string{"-p", "demo", "metadata", "mpris:length", "--all"}, &stdout, &stderr)
	if err := <-errs; err != nil {
		t.Fatal(err)
	}
	req := <-requests
	if req.Method != "Media.Metadata" || req.Params["player"] != "demo" || req.Params["key"] != "mpris:length" || req.Params["all"] != true {
		t.Fatalf("unexpected request: %+v", req)
	}
	if status != 0 || stderr.Len() > 0 || !strings.Contains(stdout.String(), `"result": 9007199254740993`) {
		t.Fatalf("status = %d, stdout = %q, stderr = %q", status, &stdout, &stderr)
	}
}

func TestMediaCLIArgs(t *testing.T) {
	t.Chdir(t.TempDir())
	method, params, err := parseMediaArgs([]string{"open", "music #100%.mp3"})
	if err != nil || method != "Media.Open" {
		t.Fatalf("open: method = %q, params = %v, error = %v", method, params, err)
	}
	uri, err := url.Parse(params["value"].(string))
	path, pathErr := filepath.Abs("music #100%.mp3")
	if err != nil || pathErr != nil || uri.Scheme != "file" || uri.Path != path {
		t.Fatalf("open URI = %v (wanted file %q), errors = %v, %v", uri, path, err, pathErr)
	}
	method, params, err = parseMediaArgs([]string{"info", "--all"})
	if err != nil || method != "Media.Info" || len(params) != 1 || params["all"] != true {
		t.Errorf("info: method = %q, params = %v, error = %v", method, params, err)
	}
	for _, args := range [][]string{
		{"--player"}, {"open"}, {"pause", "unexpected"}, {"info", "unexpected"}, {"list", "--all"}, {"unknown"},
	} {
		var stdout, stderr bytes.Buffer
		if status := runMediaCLI(args, &stdout, &stderr); status != 2 || stderr.Len() == 0 {
			t.Errorf("args %v: status = %d, stderr = %q", args, status, &stderr)
		}
	}
}
