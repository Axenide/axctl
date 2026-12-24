package main

import (
	"axctl/pkg/transport"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/url"
	"path/filepath"
	"strings"
)

const mediaUsage = `Usage: axctl media [--player NAME] [--all] <action> [argument]

  list                       List player names
  info                       Get player identity and capabilities
  metadata [KEY]             Get track metadata or one field
  status                     Get playback status
  play | pause | play-pause | stop | next | previous
  position [SECONDS[+|-]]    Get position, or seek absolutely or relatively
  volume [LEVEL[+|-]]        Get volume, or set an absolute or relative level
  loop [None|Track|Playlist] Get or set repeat mode
  shuffle [On|Off|Toggle]    Get or set shuffle
  open <URI|FILE>             Open media in the player

By default, use the first matching player that supports the action.
Use -p/--player to select a name from list, or -a/--all for per-player results.
`

func runMediaCLI(args []string, stdout, stderr io.Writer) int {
	if len(args) == 0 || (len(args) == 1 && (args[0] == "--help" || args[0] == "-h")) {
		fmt.Fprint(stdout, mediaUsage)
		return 0
	}
	method, params, err := parseMediaArgs(args)
	if err != nil {
		fmt.Fprintf(stderr, "axctl media: %v (see axctl media --help)\n", err)
		return 2
	}
	conn, err := net.Dial("unix", transport.DefaultSocketPath())
	if err != nil {
		fmt.Fprintf(stderr, "axctl media: connecting to daemon: %v\n", err)
		return 1
	}
	defer conn.Close()

	req := map[string]any{"id": 1, "method": method, "params": params}
	if err := json.NewEncoder(conn).Encode(req); err != nil {
		fmt.Fprintf(stderr, "axctl media: sending request: %v\n", err)
		return 1
	}
	var resp struct {
		Result json.RawMessage `json:"result"`
		Error  string          `json:"error"`
	}
	if err := json.NewDecoder(conn).Decode(&resp); err != nil {
		fmt.Fprintf(stderr, "axctl media: reading response: %v\n", err)
		return 1
	}
	if resp.Error != "" {
		fmt.Fprintf(stderr, "axctl media: %s\n", resp.Error)
		return 1
	}
	encoder := json.NewEncoder(stdout)
	encoder.SetIndent("", "  ")
	if err := encoder.Encode(resp.Result); err != nil {
		fmt.Fprintf(stderr, "axctl media: writing result: %v\n", err)
		return 1
	}
	return 0
}

func parseMediaArgs(args []string) (string, map[string]any, error) {
	params := make(map[string]any)
	var positional []string
	for i := 0; i < len(args); i++ {
		switch arg := args[i]; arg {
		case "-p", "--player":
			i++
			if i >= len(args) || args[i] == "" || strings.HasPrefix(args[i], "-") {
				return "", nil, fmt.Errorf("%s requires a player name", arg)
			}
			params["player"] = args[i]
		case "-a", "--all":
			params["all"] = true
		case "--":
			positional = append(positional, args[i+1:]...)
			i = len(args)
		default:
			if strings.HasPrefix(arg, "-") {
				return "", nil, fmt.Errorf("unknown option %q", arg)
			}
			positional = append(positional, arg)
		}
	}
	if len(positional) == 0 {
		return "", nil, fmt.Errorf("missing action")
	}
	action := positional[0]
	values := positional[1:]
	switch action {
	case "list":
		if len(params) != 0 {
			return "", nil, fmt.Errorf("list does not take a player selection")
		}
		fallthrough
	case "info", "status", "play", "pause", "play-pause", "stop", "next", "previous":
		if len(values) != 0 {
			return "", nil, fmt.Errorf("%s does not accept an argument", action)
		}
	case "metadata", "position", "volume", "loop", "shuffle", "open":
		if len(values) > 1 {
			return "", nil, fmt.Errorf("%s accepts at most one argument", action)
		}
		if action == "open" {
			if len(values) == 0 || values[0] == "" {
				return "", nil, fmt.Errorf("open requires a URI or file")
			}
			uri, err := mediaFileURI(values[0])
			if err != nil {
				return "", nil, err
			}
			params["value"] = uri
		} else if len(values) == 1 {
			if action == "metadata" {
				params["key"] = values[0]
			} else {
				params["value"] = values[0]
			}
		}
	default:
		return "", nil, fmt.Errorf("unknown action %q", action)
	}
	return "Media." + capitalize(action), params, nil
}

func mediaFileURI(value string) (string, error) {
	parsed, err := url.Parse(value)
	if err == nil && parsed.IsAbs() {
		return value, nil
	}
	if err != nil && strings.Contains(value, "://") {
		return "", err
	}
	path, err := filepath.Abs(value)
	if err != nil {
		return "", err
	}
	return (&url.URL{Scheme: "file", Path: path}).String(), nil
}
