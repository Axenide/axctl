package main

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"strings"

	"axctl/pkg/server"
)

const clipboardCopyLimit = 16 << 20

const clipboardUsage = `Usage: axctl clipboard <action>

  copy [--mime MIME]            Copy bytes from stdin (default: text/plain;charset=utf-8)
  paste [--mime MIME] [--id ID] Write current or historical bytes to stdout
  history                       List history metadata as JSON
  restore ID                    Advertise a history item's representations as the current clipboard
  clear                        Clear only the active selection; leave history intact
  types                        List active selection MIME types as a JSON array
  status                        Show clipboard availability and MIME types as JSON
`

func runClipboardCLI(args []string, stdin io.Reader, stdout, stderr io.Writer) int {
	fail := func(format string, values ...any) int {
		fmt.Fprintf(stderr, "axctl clipboard: "+format+"\n", values...)
		return 1
	}
	if len(args) == 0 || (len(args) == 1 && (args[0] == "--help" || args[0] == "-h")) {
		if _, err := io.WriteString(stdout, clipboardUsage); err != nil {
			return fail("writing help: %v", err)
		}
		return 0
	}
	method, params, err := parseClipboardArgs(args)
	if err != nil {
		fmt.Fprintf(stderr, "axctl clipboard: %v (see axctl clipboard --help)\n", err)
		return 2
	}
	if method == "Clipboard.Copy" {
		data, err := io.ReadAll(io.LimitReader(stdin, clipboardCopyLimit+1))
		if err != nil {
			return fail("reading stdin: %v", err)
		}
		if len(data) > clipboardCopyLimit {
			return fail("stdin exceeds 16 MiB")
		}
		params["data"] = base64.StdEncoding.EncodeToString(data)
	}
	conn, err := net.Dial("unix", defaultSocketPath())
	if err != nil {
		return fail("connecting to daemon: %v", err)
	}
	defer conn.Close()
	if err := server.VerifyPeerUID(conn); err != nil {
		return fail("verifying daemon identity: %v", err)
	}

	req := map[string]any{"id": 1, "method": method, "params": params}
	if err := json.NewEncoder(conn).Encode(req); err != nil {
		return fail("sending request: %v", err)
	}
	var resp struct {
		Result json.RawMessage `json:"result"`
		Error  string          `json:"error"`
	}
	if err := json.NewDecoder(conn).Decode(&resp); err != nil {
		return fail("reading response: invalid or incomplete daemon response")
	}
	if resp.Error != "" {
		return fail("%s", resp.Error)
	}
	switch method {
	case "Clipboard.Copy", "Clipboard.Restore", "Clipboard.Clear":
		var ok bool
		if err := json.Unmarshal(resp.Result, &ok); err != nil || !ok {
			return fail("daemon did not confirm success")
		}
	case "Clipboard.Paste":
		var result struct {
			Data *string `json:"data"`
		}
		if err := json.Unmarshal(resp.Result, &result); err != nil || result.Data == nil {
			return fail("invalid paste response")
		}
		data, err := base64.StdEncoding.DecodeString(*result.Data)
		if err != nil {
			return fail("invalid paste data")
		}
		if _, err := io.Copy(stdout, bytes.NewReader(data)); err != nil {
			return fail("writing clipboard bytes: %v", err)
		}
	default:
		encoder := json.NewEncoder(stdout)
		encoder.SetIndent("", "  ")
		if err := encoder.Encode(resp.Result); err != nil {
			return fail("writing result: %v", err)
		}
	}
	return 0
}

func parseClipboardArgs(args []string) (string, map[string]string, error) {
	action, values := args[0], args[1:]
	params := make(map[string]string)
	switch action {
	case "copy", "paste":
		for len(values) > 0 {
			option := values[0]
			var key string
			switch {
			case option == "--mime":
				key = "mimeType"
			case option == "--id" && action == "paste":
				key = "id"
			default:
				return "", nil, fmt.Errorf("unexpected argument to %s", action)
			}
			if len(values) < 2 || values[1] == "" || strings.HasPrefix(values[1], "-") {
				return "", nil, fmt.Errorf("%s requires a value", option)
			}
			if _, ok := params[key]; ok {
				return "", nil, fmt.Errorf("%s may only be specified once", option)
			}
			params[key] = values[1]
			values = values[2:]
		}
		if action == "copy" && params["mimeType"] == "" {
			params["mimeType"] = "text/plain;charset=utf-8"
		}
	case "restore":
		if len(values) != 1 || values[0] == "" || strings.HasPrefix(values[0], "-") {
			return "", nil, fmt.Errorf("restore requires one history ID")
		}
		params["id"] = values[0]
	case "history", "status", "clear", "types":
		if len(values) != 0 {
			return "", nil, fmt.Errorf("%s does not accept arguments", action)
		}
	default:
		return "", nil, fmt.Errorf("unknown action")
	}
	return "Clipboard." + capitalize(action), params, nil
}
