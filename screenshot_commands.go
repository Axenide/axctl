package main

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strconv"
	"strings"
)

const screenshotUsage = `Usage: axctl screenshot capture [flags]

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

`

func isScreenshotAction(action string) bool {
	switch action {
	case "capture":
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
	allowOutput    bool
	allowClipboard bool
}

func parseScreenshotArgs(args []string) (map[string]any, error) {
	if len(args) == 0 {
		return nil, fmt.Errorf("unknown action")
	}
	switch args[0] {
	case "capture":
		return parseScreenshotTargetArgs(args[1:], screenshotFlagOptions{allowOutput: true, allowClipboard: true})
	default:
		return nil, fmt.Errorf("unknown action")
	}
}

func parseScreenshotTargetArgs(values []string, opts screenshotFlagOptions) (map[string]any, error) {
	params := make(map[string]any)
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
