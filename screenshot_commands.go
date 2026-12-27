package main

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/signal"
	"strconv"
	"strings"
	"syscall"
)

const screenshotUsage = `Usage: axctl screenshot capture [flags]
       axctl screenshot record [flags]
       axctl screenshot stream-start [flags]
       axctl screenshot stream-stop (--session ID | ID)

capture:
  capture [--monitor SEL | --window [ID] | --region X,Y,W,H | --all]
          [--output PATH | --output -] [--clipboard] [--cursor]

  Modes (mutually exclusive; default is the focused monitor):
    --monitor SEL                 Capture one monitor by name or ID
    --window [ID]                 Capture a window (active window if ID omitted);
                                  real surface capture when the compositor offers it,
                                  otherwise an output-region crop of its geometry
    --region X,Y,W,H              Capture a logical region (width/height must be positive)
    --all                         Capture all outputs best-effort

  Options:
    --output PATH                 Write the PNG to PATH (a leading ~/ is expanded).
                                  The directory must already exist.
    --output -                    Write the raw PNG bytes to stdout; nothing else
                                  is written to stdout
    --clipboard                   Also copy the PNG to the clipboard as image/png
    --cursor                      Overlay the cursor in the capture

  Flags accept both --flag value and --flag=value forms. For --window, the
  ID is optional: a following token is used as the ID only when present and
  not starting with "-".

  By default the screenshot is written to $XDG_PICTURES_DIR, or ~/Pictures
  when that is unset, as axctl-<YYYYMMDD-HHMMSS>.png (with -1, -2, ... added
  when the name is taken). Use --output - to write the PNG to stdout instead.
  Other runs print the capture result as JSON.

record:
  record [--monitor SEL | --window [ID] | --region X,Y,W,H | --all]
         [--cursor] [--output PATH] [--fps N] [--encoder auto|gpu|cpu]
         [--codec h264|hevc|av1|vp9] [--source native|portal] [--bitrate RATE]

  Record video with ffmpeg (required). The container is derived from the
  --output extension (.mp4, .mov, .mkv, .webm). --codec defaults to h264
  (vp9 only in webm/mkv output; hevc is not supported in webm output).
  --encoder defaults to auto: auto prefers a GPU encoder (NVENC/VAAPI)
  when ffmpeg offers one and otherwise falls back to a CPU encoder;
  gpu fails if no GPU encoder is available. With no --output, the
  recording is written as axctl-record-<YYYYMMDD-HHMMSS>.mp4
  to $XDG_VIDEOS_DIR, or ~/Videos when that is unset. --fps defaults to 30.
  GPU encoders default to quality-based encoding (NVENC VBR CQ23; VAAPI
  ~0.1 bit/pixel) unless --bitrate is given.
  Press Ctrl+C (SIGINT) or send SIGTERM to stop and finalize the recording;
  the result is then printed as JSON. --source defaults to native; portal
  captures through xdg-desktop-portal/PipeWire (a selection dialog may
  appear the first time; gst-launch-1.0 is required) and supports only
  --monitor and --window, where the dialog selection is authoritative.

stream-start:
  stream-start [--monitor SEL | --window [ID] | --region X,Y,W,H | --all]
               [--cursor] [--interval-ms N] [--source native|portal]

  Start a continuous stream session. Subscribe with axctl subscribe to
  receive Event.ScreenshotFrame notifications carrying JPEG thumbnails.
  --interval-ms defaults to 100. --source portal behaves as for record.

stream-stop:
  stream-stop (--session ID | ID)

  Stop a stream session started with stream-start.
`

func isScreenshotAction(action string) bool {
	switch action {
	case "capture", "record", "stream-start", "stream-stop":
		return true
	default:
		return false
	}
}

func runScreenshotCLI(args []string, stdout, stderr io.Writer) int {
	fail := func(format string, values ...any) int {
		fmt.Fprintf(stderr, "axctl screenshot: "+format+"\n", values...)
		return 1
	}
	if len(args) == 0 || (len(args) == 1 && (args[0] == "--help" || args[0] == "-h")) ||
		(len(args) == 2 && isScreenshotAction(args[0]) && (args[1] == "--help" || args[1] == "-h")) {
		if _, err := io.WriteString(stdout, screenshotUsage); err != nil {
			return fail("writing help: %v", err)
		}
		return 0
	}
	params, err := parseScreenshotArgs(args)
	if err != nil {
		fmt.Fprintf(stderr, "axctl screenshot: %v (see axctl screenshot --help)\n", err)
		return 2
	}

	call := func(method string, p map[string]any) (daemonResponse, int, bool) {
		resp, err := rpcCall(method, p, true)
		if err != nil {
			if errors.Is(err, errRPCRead) {
				return daemonResponse{}, fail("reading response: invalid or incomplete daemon response"), false
			}
			return daemonResponse{}, fail("%v", err), false
		}
		if resp.Error != "" {
			return resp, fail("%s", resp.Error), false
		}
		return resp, 0, true
	}
	printResult := func(resp daemonResponse) int {
		encoder := json.NewEncoder(stdout)
		encoder.SetIndent("", "  ")
		if err := encoder.Encode(resp.Result); err != nil {
			return fail("writing result: %v", err)
		}
		return 0
	}

	switch args[0] {
	case "record":
		ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
		defer stop()
		resp, code, ok := call("Screenshot.RecordStart", params)
		if !ok {
			return code
		}
		var started struct {
			SessionID string `json:"sessionId"`
			Path      string `json:"path"`
		}
		if err := json.Unmarshal(resp.Result, &started); err != nil || started.SessionID == "" {
			return fail("invalid recording response")
		}
		if _, err := fmt.Fprintf(stderr, "Recording to %s (session %s); Ctrl+C to stop\n", started.Path, started.SessionID); err != nil {
			return fail("writing recording status: %v", err)
		}
		<-ctx.Done()
		stop()
		resp, code, ok = call("Screenshot.RecordStop", map[string]any{"sessionId": started.SessionID})
		if !ok {
			return code
		}
		return printResult(resp)
	case "stream-start":
		resp, code, ok := call("Screenshot.StreamStart", params)
		if !ok {
			return code
		}
		return printResult(resp)
	case "stream-stop":
		resp, code, ok := call("Screenshot.StreamStop", params)
		if !ok {
			return code
		}
		return printResult(resp)
	}

	resp, code, ok := call("Screenshot.Capture", params)
	if !ok {
		return code
	}
	if params["output"] == "-" {
		var result struct {
			Data *string `json:"data"`
		}
		if err := json.Unmarshal(resp.Result, &result); err != nil || result.Data == nil {
			return fail("invalid screenshot response")
		}
		data, err := base64.StdEncoding.DecodeString(*result.Data)
		if err != nil {
			return fail("invalid screenshot data")
		}
		if _, err := stdout.Write(data); err != nil {
			return fail("writing screenshot bytes: %v", err)
		}
		return 0
	}
	return printResult(resp)
}

type screenshotFlagOptions struct {
	allowOutput       bool
	allowClipboard    bool
	allowFPS          bool
	defaultFPS        bool
	allowIntervalMs   bool
	defaultIntervalMs bool
	allowEncoder      bool
	defaultEncoder    bool
	allowCodec        bool
	defaultCodec      bool
	allowSource       bool
	allowBitrate      bool
}

func parseScreenshotArgs(args []string) (map[string]any, error) {
	if len(args) == 0 {
		return nil, fmt.Errorf("unknown action")
	}
	switch args[0] {
	case "capture":
		return parseScreenshotTargetArgs(args[1:], screenshotFlagOptions{allowOutput: true, allowClipboard: true})
	case "record":
		return parseScreenshotTargetArgs(args[1:], screenshotFlagOptions{allowOutput: true, allowFPS: true, defaultFPS: true, allowEncoder: true, defaultEncoder: true, allowCodec: true, defaultCodec: true, allowSource: true, allowBitrate: true})
	case "stream-start":
		return parseScreenshotTargetArgs(args[1:], screenshotFlagOptions{allowIntervalMs: true, defaultIntervalMs: true, allowSource: true})
	case "stream-stop":
		return parseScreenshotStreamStopArgs(args[1:])
	default:
		return nil, fmt.Errorf("unknown action")
	}
}

func parseScreenshotTargetArgs(values []string, opts screenshotFlagOptions) (map[string]any, error) {
	params := make(map[string]any)
	if opts.defaultFPS {
		params["fps"] = 30
	}
	if opts.defaultIntervalMs {
		params["intervalMs"] = 100
	}
	if opts.defaultEncoder {
		params["encoder"] = "auto"
	}
	if opts.defaultCodec {
		params["codec"] = "h264"
	}
	mode := ""
	setMode := func(m string) error {
		if mode != "" {
			return fmt.Errorf("--monitor, --window, --region and --all are mutually exclusive")
		}
		mode = m
		params["mode"] = m
		return nil
	}
	seenOutput := false
	seenFPS := false
	seenIntervalMs := false
	seenEncoder := false
	seenCodec := false
	seenSource := false
	seenBitrate := false

	splitFlag := func(token string) (name, value string, hasValue bool) {
		if idx := strings.Index(token, "="); idx >= 0 {
			return token[:idx], token[idx+1:], true
		}
		return token, "", false
	}
	parseBoolFlag := func(name, value string, hasValue bool) (bool, error) {
		if !hasValue {
			return true, nil
		}
		v, err := strconv.ParseBool(value)
		if err != nil {
			return false, fmt.Errorf("%s requires a boolean value", name)
		}
		return v, nil
	}
	intFlagValue := func(flag string, values []string, value string, hasValue bool) (int, []string, error) {
		if !hasValue {
			if len(values) < 2 || values[1] == "" {
				return 0, values, fmt.Errorf("%s requires a value", flag)
			}
			value = values[1]
			values = values[2:]
		} else {
			if value == "" {
				return 0, values, fmt.Errorf("%s requires a value", flag)
			}
			values = values[1:]
		}
		n, err := strconv.Atoi(value)
		if err != nil {
			return 0, values, fmt.Errorf("%s requires an integer value", flag)
		}
		return n, values, nil
	}
	stringFlagValue := func(flag string, values []string, value string, hasValue bool) (string, []string, error) {
		if !hasValue {
			if len(values) < 2 || values[1] == "" {
				return "", values, fmt.Errorf("%s requires a value", flag)
			}
			value = values[1]
			values = values[2:]
		} else {
			if value == "" {
				return "", values, fmt.Errorf("%s requires a value", flag)
			}
			values = values[1:]
		}
		return value, values, nil
	}

	for len(values) > 0 {
		token := values[0]
		name, value, hasValue := splitFlag(token)
		switch name {
		case "--monitor":
			if err := setMode("monitor"); err != nil {
				return nil, err
			}
			if !hasValue {
				if len(values) < 2 || values[1] == "" || strings.HasPrefix(values[1], "-") {
					return nil, fmt.Errorf("--monitor requires a value")
				}
				value = values[1]
				values = values[2:]
			} else {
				if value == "" {
					return nil, fmt.Errorf("--monitor requires a value")
				}
				values = values[1:]
			}
			params["monitor"] = value
		case "--window":
			if err := setMode("window"); err != nil {
				return nil, err
			}
			values = values[1:]
			if hasValue {
				if value != "" {
					params["windowId"] = value
				}
			} else if len(values) > 0 && values[0] != "" && !strings.HasPrefix(values[0], "-") {
				params["windowId"] = values[0]
				values = values[1:]
			}
		case "--region":
			if err := setMode("region"); err != nil {
				return nil, err
			}
			if !hasValue {
				if len(values) < 2 || values[1] == "" {
					return nil, fmt.Errorf("--region requires a value")
				}
				value = values[1]
				values = values[2:]
			} else {
				values = values[1:]
			}
			region, err := parseScreenshotRegion(value)
			if err != nil {
				return nil, err
			}
			params["region"] = region
		case "--all":
			v, err := parseBoolFlag(name, value, hasValue)
			if err != nil {
				return nil, err
			}
			values = values[1:]
			if v {
				if err := setMode("all"); err != nil {
					return nil, err
				}
			}
		case "--output":
			if !opts.allowOutput {
				return nil, fmt.Errorf("unknown flag %s", token)
			}
			if seenOutput {
				return nil, fmt.Errorf("--output may only be specified once")
			}
			seenOutput = true
			if !hasValue {
				if len(values) < 2 || values[1] == "" || (strings.HasPrefix(values[1], "-") && values[1] != "-") {
					return nil, fmt.Errorf("--output requires a value")
				}
				value = values[1]
				values = values[2:]
			} else {
				if value == "" {
					return nil, fmt.Errorf("--output requires a value")
				}
				values = values[1:]
			}
			params["output"] = value
		case "--clipboard":
			if !opts.allowClipboard {
				return nil, fmt.Errorf("unknown flag %s", token)
			}
			v, err := parseBoolFlag(name, value, hasValue)
			if err != nil {
				return nil, err
			}
			values = values[1:]
			if v {
				params["clipboard"] = true
			}
		case "--cursor":
			v, err := parseBoolFlag(name, value, hasValue)
			if err != nil {
				return nil, err
			}
			values = values[1:]
			if v {
				params["overlayCursor"] = true
			}
		case "--fps":
			if !opts.allowFPS {
				return nil, fmt.Errorf("unknown flag %s", token)
			}
			if seenFPS {
				return nil, fmt.Errorf("--fps may only be specified once")
			}
			seenFPS = true
			n, rest, err := intFlagValue("--fps", values, value, hasValue)
			if err != nil {
				return nil, err
			}
			values = rest
			params["fps"] = n
		case "--interval-ms":
			if !opts.allowIntervalMs {
				return nil, fmt.Errorf("unknown flag %s", token)
			}
			if seenIntervalMs {
				return nil, fmt.Errorf("--interval-ms may only be specified once")
			}
			seenIntervalMs = true
			n, rest, err := intFlagValue("--interval-ms", values, value, hasValue)
			if err != nil {
				return nil, err
			}
			values = rest
			params["intervalMs"] = n
		case "--encoder":
			if !opts.allowEncoder {
				return nil, fmt.Errorf("unknown flag %s", token)
			}
			if seenEncoder {
				return nil, fmt.Errorf("--encoder may only be specified once")
			}
			seenEncoder = true
			v, rest, err := stringFlagValue("--encoder", values, value, hasValue)
			if err != nil {
				return nil, err
			}
			values = rest
			v = strings.ToLower(v)
			switch v {
			case "auto", "gpu", "cpu":
			default:
				return nil, fmt.Errorf("invalid --encoder %q (must be auto, gpu, or cpu)", v)
			}
			params["encoder"] = v
		case "--codec":
			if !opts.allowCodec {
				return nil, fmt.Errorf("unknown flag %s", token)
			}
			if seenCodec {
				return nil, fmt.Errorf("--codec may only be specified once")
			}
			seenCodec = true
			v, rest, err := stringFlagValue("--codec", values, value, hasValue)
			if err != nil {
				return nil, err
			}
			values = rest
			v = strings.ToLower(v)
			switch v {
			case "h264", "hevc", "av1", "vp9":
			default:
				return nil, fmt.Errorf("invalid --codec %q (must be h264, hevc, av1, or vp9)", v)
			}
			params["codec"] = v
		case "--source":
			if !opts.allowSource {
				return nil, fmt.Errorf("unknown flag %s", token)
			}
			if seenSource {
				return nil, fmt.Errorf("--source may only be specified once")
			}
			seenSource = true
			v, rest, err := stringFlagValue("--source", values, value, hasValue)
			if err != nil {
				return nil, err
			}
			values = rest
			v = strings.ToLower(v)
			switch v {
			case "native", "portal":
			default:
				return nil, fmt.Errorf("invalid --source %q (must be native, or portal)", v)
			}
			params["source"] = v
		case "--bitrate":
			if !opts.allowBitrate {
				return nil, fmt.Errorf("unknown flag %s", token)
			}
			if seenBitrate {
				return nil, fmt.Errorf("--bitrate may only be specified once")
			}
			seenBitrate = true
			v, rest, err := stringFlagValue("--bitrate", values, value, hasValue)
			if err != nil {
				return nil, err
			}
			values = rest
			normalized, err := normalizeCLIBitrate(v)
			if err != nil {
				return nil, err
			}
			params["bitrate"] = normalized
		default:
			if strings.HasPrefix(token, "-") {
				return nil, fmt.Errorf("unknown flag %s", token)
			}
			return nil, fmt.Errorf("unexpected argument %q", token)
		}
	}
	if mode == "" {
		params["mode"] = "monitor"
	}
	return params, nil
}

func normalizeCLIBitrate(v string) (string, error) {
	trimmed := strings.TrimSpace(v)
	i := 0
	for i < len(trimmed) && trimmed[i] >= '0' && trimmed[i] <= '9' {
		i++
	}
	if i == 0 {
		return "", fmt.Errorf("invalid --bitrate %q (expected e.g. 800k, 12M, or bits/s)", v)
	}
	if i == len(trimmed) {
		return trimmed, nil
	}
	if i == len(trimmed)-1 {
		switch trimmed[i] {
		case 'k', 'K':
			return trimmed[:i] + "K", nil
		case 'm', 'M':
			return trimmed[:i] + "M", nil
		case 'g', 'G':
			return trimmed[:i] + "G", nil
		}
	}
	return "", fmt.Errorf("invalid --bitrate %q (expected e.g. 800k, 12M, or bits/s)", v)
}

func parseScreenshotStreamStopArgs(values []string) (map[string]any, error) {
	sessionID := ""
	seen := false
	for len(values) > 0 {
		token := values[0]
		if strings.HasPrefix(token, "-") {
			name, value, hasValue := token, "", false
			if idx := strings.Index(token, "="); idx >= 0 {
				name, value, hasValue = token[:idx], token[idx+1:], true
			}
			if name != "--session" {
				return nil, fmt.Errorf("unknown flag %s", token)
			}
			if seen {
				return nil, fmt.Errorf("--session may only be specified once")
			}
			if !hasValue {
				if len(values) < 2 || values[1] == "" || strings.HasPrefix(values[1], "-") {
					return nil, fmt.Errorf("--session requires a value")
				}
				value = values[1]
				values = values[2:]
			} else {
				if value == "" {
					return nil, fmt.Errorf("--session requires a value")
				}
				values = values[1:]
			}
			seen = true
			sessionID = value
			continue
		}
		if seen {
			return nil, fmt.Errorf("unexpected argument %q", token)
		}
		seen = true
		sessionID = token
		values = values[1:]
	}
	if !seen || sessionID == "" {
		return nil, fmt.Errorf("stream-stop requires a session ID (--session ID or positional ID)")
	}
	return map[string]any{"sessionId": sessionID}, nil
}

func parseScreenshotRegion(value string) (map[string]any, error) {
	parts := strings.Split(value, ",")
	if len(parts) != 4 {
		return nil, fmt.Errorf("--region requires X,Y,W,H")
	}
	nums := make([]int, 4)
	for i, part := range parts {
		n, err := strconv.Atoi(strings.TrimSpace(part))
		if err != nil {
			return nil, fmt.Errorf("--region requires X,Y,W,H integers")
		}
		nums[i] = n
	}
	if nums[2] <= 0 || nums[3] <= 0 {
		return nil, fmt.Errorf("--region width and height must be positive")
	}
	return map[string]any{"x": nums[0], "y": nums[1], "width": nums[2], "height": nums[3]}, nil
}
