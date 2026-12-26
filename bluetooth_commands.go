package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"math"
	"net"
	"strconv"
	"strings"
	"time"

	"axctl/pkg/bluetooth"
)

const bluetoothUsage = `Usage: axctl bluetooth <action> [args]

  status                  Show Bluetooth backend and adapters
  capabilities            Show Bluetooth backend capabilities
  adapters                List Bluetooth adapters
  adapter-set [--adapter ID] [--alias NAME] [--powered|--unpowered] [--discoverable|--no-discoverable] [--pairable|--no-pairable] [--connectable|--no-connectable] [--discoverable-timeout SEC] [--pairable-timeout SEC]
                          Set adapter properties
  power on|off [--adapter ID]
                          Power an adapter on or off
  discoverable on|off [--adapter ID]
                          Set adapter discoverable on or off
  pairable on|off [--adapter ID]
                          Set adapter pairable on or off
  scan [--adapter ID] [--duration SEC] [--transport auto|bredr|le] [--uuid UUID ...]
                          Scan for devices
  discovery-start [--adapter ID] [--transport auto|bredr|le] [--uuid UUID ...]
                          Start discovery
  discovery-stop [--adapter ID]
                          Stop discovery
  discovery-filters [--adapter ID]
                          List supported discovery filters
  devices [--adapter ID]  List devices (all adapters if ID omitted)
  device <ADDRESS> [--adapter ID]
                          Get one device
  pair <ADDRESS> [--adapter ID]
                          Pair with a device (interactive)
  cancel-pairing <ADDRESS> [--adapter ID]
                          Cancel pairing
  connect <ADDRESS> [--adapter ID]
                          Connect a device
  disconnect <ADDRESS> [--adapter ID]
                          Disconnect a device
  connect-profile <ADDRESS> <UUID> [--adapter ID]
                          Connect a profile
  disconnect-profile <ADDRESS> <UUID> [--adapter ID]
                          Disconnect a profile
  remove <ADDRESS> [--adapter ID]
                          Remove a device (alias: unpair)
  trust <ADDRESS> on|off [--adapter ID]
                          Trust or untrust a device
  block <ADDRESS> on|off [--adapter ID]
                          Block or unblock a device
  alias <ADDRESS> <NAME> [--adapter ID]
                          Set a device alias
  pairing-pending         List pending pairing prompts
  pairing-reply <ID> [--pin PIN|--passkey N|--accept|--reject]
                          Reply to a pairing prompt
  pairing-cancel <ID>     Cancel a pairing prompt
  help                    Show this help
`

var bluetoothValueFlags = map[string]bool{
	"adapter":              true,
	"alias":                true,
	"duration":             true,
	"transport":            true,
	"uuid":                 true,
	"discoverable-timeout": true,
	"pairable-timeout":     true,
	"pin":                  true,
	"passkey":              true,
}

var bluetoothBoolFlags = map[string]bool{
	"powered":         true,
	"unpowered":       true,
	"discoverable":    true,
	"no-discoverable": true,
	"pairable":        true,
	"no-pairable":     true,
	"connectable":     true,
	"no-connectable":  true,
	"accept":          true,
	"reject":          true,
}

type bluetoothFlags struct {
	values     map[string]string
	bools      map[string]bool
	present    map[string]bool
	boolOrder  []string
	uuids      []string
	positional []string
}

func parseBluetoothFlags(args []string) (bluetoothFlags, error) {
	flags := bluetoothFlags{
		values:  map[string]string{},
		bools:   map[string]bool{},
		present: map[string]bool{},
	}
	for i := 0; i < len(args); i++ {
		arg := args[i]
		if arg == "--" {
			flags.positional = append(flags.positional, args[i+1:]...)
			break
		}
		if strings.HasPrefix(arg, "--") && len(arg) > 2 {
			name := arg[2:]
			inline := ""
			hasInline := false
			if idx := strings.Index(name, "="); idx >= 0 {
				inline = name[idx+1:]
				name = name[:idx]
				hasInline = true
			}
			switch {
			case bluetoothValueFlags[name]:
				var value string
				if hasInline {
					value = inline
					if value == "" {
						return flags, fmt.Errorf("--%s requires a value", name)
					}
				} else {
					if i+1 >= len(args) || args[i+1] == "" || strings.HasPrefix(args[i+1], "-") {
						return flags, fmt.Errorf("--%s requires a value", name)
					}
					i++
					value = args[i]
				}
				flags.present[name] = true
				if name == "uuid" {
					flags.uuids = append(flags.uuids, value)
				} else {
					flags.values[name] = value
				}
			case bluetoothBoolFlags[name]:
				value := true
				if hasInline {
					parsed, err := parseBluetoothBoolValue(inline)
					if err != nil {
						return flags, fmt.Errorf("--%s: %v", name, err)
					}
					value = parsed
				}
				flags.present[name] = true
				flags.bools[name] = value
				flags.boolOrder = append(flags.boolOrder, name)
			default:
				return flags, fmt.Errorf("unknown option %q", arg)
			}
			continue
		}
		if strings.HasPrefix(arg, "-") && arg != "-" {
			return flags, fmt.Errorf("unknown option %q", arg)
		}
		flags.positional = append(flags.positional, arg)
	}
	return flags, nil
}

func parseBluetoothBoolValue(s string) (bool, error) {
	switch strings.ToLower(strings.TrimSpace(s)) {
	case "true", "1", "yes", "on":
		return true, nil
	case "false", "0", "no", "off":
		return false, nil
	default:
		return false, fmt.Errorf("invalid boolean value %q", s)
	}
}

func parseBluetoothOnOff(s string) (bool, error) {
	switch strings.ToLower(s) {
	case "on":
		return true, nil
	case "off":
		return false, nil
	default:
		return false, fmt.Errorf("expected on or off, got %q", s)
	}
}

func parseBluetoothArgs(args []string) (string, map[string]any, error) {
	if len(args) == 0 {
		return "", nil, fmt.Errorf("missing action")
	}
	action := args[0]
	flags, err := parseBluetoothFlags(args[1:])
	if err != nil {
		return "", nil, err
	}
	params := make(map[string]any)
	method := ""
	checkAllowed := func(allowed map[string]bool) error {
		for name := range flags.present {
			if !allowed[name] {
				return fmt.Errorf("%s does not take option --%s", action, name)
			}
		}
		return nil
	}
	expectPos := func(n int) error {
		if len(flags.positional) != n {
			return fmt.Errorf("%s expects %d argument(s), got %d", action, n, len(flags.positional))
		}
		return nil
	}
	setAdapter := func() {
		if flags.present["adapter"] {
			params["adapter"] = flags.values["adapter"]
		}
	}
	adapterOnly := map[string]bool{"adapter": true}

	switch action {
	case "status", "capabilities", "adapters", "pairing-pending":
		if err := checkAllowed(nil); err != nil {
			return "", nil, err
		}
		if err := expectPos(0); err != nil {
			return "", nil, err
		}
		method = "Bluetooth." + capitalize(action)
	case "adapter-set":
		allowed := map[string]bool{
			"adapter": true, "alias": true,
			"powered": true, "unpowered": true,
			"discoverable": true, "no-discoverable": true,
			"pairable": true, "no-pairable": true,
			"connectable": true, "no-connectable": true,
			"discoverable-timeout": true, "pairable-timeout": true,
		}
		if err := checkAllowed(allowed); err != nil {
			return "", nil, err
		}
		if err := expectPos(0); err != nil {
			return "", nil, err
		}
		setAdapter()
		if flags.present["alias"] {
			params["alias"] = flags.values["alias"]
		}
		for _, name := range flags.boolOrder {
			value := flags.bools[name]
			effective := value
			if name == "unpowered" || strings.HasPrefix(name, "no-") {
				effective = !value
			}
			switch name {
			case "powered", "unpowered":
				params["powered"] = effective
			case "discoverable", "no-discoverable":
				params["discoverable"] = effective
			case "pairable", "no-pairable":
				params["pairable"] = effective
			case "connectable", "no-connectable":
				params["connectable"] = effective
			}
		}
		for _, tc := range []struct{ flag, key string }{
			{"discoverable-timeout", "discoverable_timeout"},
			{"pairable-timeout", "pairable_timeout"},
		} {
			if flags.present[tc.flag] {
				n, err := strconv.ParseUint(flags.values[tc.flag], 10, 32)
				if err != nil {
					return "", nil, fmt.Errorf("--%s must be a non-negative integer", tc.flag)
				}
				params[tc.key] = uint32(n)
			}
		}
		method = "Bluetooth.AdapterSet"
	case "power", "discoverable", "pairable":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(1); err != nil {
			return "", nil, err
		}
		on, err := parseBluetoothOnOff(flags.positional[0])
		if err != nil {
			return "", nil, err
		}
		setAdapter()
		key := map[string]string{
			"power":        "powered",
			"discoverable": "discoverable",
			"pairable":     "pairable",
		}[action]
		params[key] = on
		method = "Bluetooth.AdapterSet"
	case "scan":
		allowed := map[string]bool{"adapter": true, "duration": true, "transport": true, "uuid": true}
		if err := checkAllowed(allowed); err != nil {
			return "", nil, err
		}
		if err := expectPos(0); err != nil {
			return "", nil, err
		}
		setAdapter()
		if flags.present["duration"] {
			seconds, err := strconv.ParseFloat(flags.values["duration"], 64)
			if err != nil || seconds < 0 {
				return "", nil, fmt.Errorf("--duration must be a non-negative number of seconds")
			}
			params["duration_ms"] = int64(math.Round(seconds * 1000))
		}
		filter, err := bluetoothDiscoveryFilter(flags)
		if err != nil {
			return "", nil, err
		}
		if filter != nil {
			params["filter"] = filter
		}
		method = "Bluetooth.Scan"
	case "discovery-start":
		allowed := map[string]bool{"adapter": true, "transport": true, "uuid": true}
		if err := checkAllowed(allowed); err != nil {
			return "", nil, err
		}
		if err := expectPos(0); err != nil {
			return "", nil, err
		}
		setAdapter()
		filter, err := bluetoothDiscoveryFilter(flags)
		if err != nil {
			return "", nil, err
		}
		if filter != nil {
			params["filter"] = filter
		}
		method = "Bluetooth.DiscoveryStart"
	case "discovery-stop":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(0); err != nil {
			return "", nil, err
		}
		setAdapter()
		method = "Bluetooth.DiscoveryStop"
	case "discovery-filters":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(0); err != nil {
			return "", nil, err
		}
		setAdapter()
		method = "Bluetooth.DiscoveryFilters"
	case "devices":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(0); err != nil {
			return "", nil, err
		}
		setAdapter()
		method = "Bluetooth.Devices"
	case "device":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(1); err != nil {
			return "", nil, err
		}
		setAdapter()
		params["device"] = flags.positional[0]
		method = "Bluetooth.DeviceGet"
	case "pair":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(1); err != nil {
			return "", nil, err
		}
		setAdapter()
		params["device"] = flags.positional[0]
		method = "Bluetooth.Pair"
	case "cancel-pairing":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(1); err != nil {
			return "", nil, err
		}
		setAdapter()
		params["device"] = flags.positional[0]
		method = "Bluetooth.CancelPairing"
	case "connect":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(1); err != nil {
			return "", nil, err
		}
		setAdapter()
		params["device"] = flags.positional[0]
		method = "Bluetooth.Connect"
	case "disconnect":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(1); err != nil {
			return "", nil, err
		}
		setAdapter()
		params["device"] = flags.positional[0]
		method = "Bluetooth.Disconnect"
	case "connect-profile", "disconnect-profile":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(2); err != nil {
			return "", nil, err
		}
		setAdapter()
		params["device"] = flags.positional[0]
		params["uuid"] = flags.positional[1]
		method = "Bluetooth." + capitalize(action)
	case "remove", "unpair":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(1); err != nil {
			return "", nil, err
		}
		setAdapter()
		params["device"] = flags.positional[0]
		method = "Bluetooth.RemoveDevice"
	case "trust", "block":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(2); err != nil {
			return "", nil, err
		}
		on, err := parseBluetoothOnOff(flags.positional[1])
		if err != nil {
			return "", nil, err
		}
		setAdapter()
		params["device"] = flags.positional[0]
		if action == "trust" {
			params["trusted"] = on
		} else {
			params["blocked"] = on
		}
		method = "Bluetooth.DeviceSet"
	case "alias":
		if err := checkAllowed(adapterOnly); err != nil {
			return "", nil, err
		}
		if err := expectPos(2); err != nil {
			return "", nil, err
		}
		setAdapter()
		params["device"] = flags.positional[0]
		params["alias"] = flags.positional[1]
		method = "Bluetooth.DeviceSet"
	case "pairing-reply":
		allowed := map[string]bool{"pin": true, "passkey": true, "accept": true, "reject": true}
		if err := checkAllowed(allowed); err != nil {
			return "", nil, err
		}
		if err := expectPos(1); err != nil {
			return "", nil, err
		}
		modes := 0
		for _, name := range []string{"pin", "passkey", "accept", "reject"} {
			if flags.present[name] {
				modes++
			}
		}
		if modes != 1 {
			return "", nil, fmt.Errorf("pairing-reply requires exactly one of --pin, --passkey, --accept, or --reject")
		}
		params["id"] = flags.positional[0]
		switch {
		case flags.present["pin"]:
			params["pincode"] = flags.values["pin"]
		case flags.present["passkey"]:
			n, err := strconv.ParseUint(flags.values["passkey"], 10, 32)
			if err != nil || n > 999999 {
				return "", nil, fmt.Errorf("--passkey must be between 0 and 999999")
			}
			params["passkey"] = uint32(n)
		case flags.present["accept"]:
			params["accept"] = flags.bools["accept"]
		case flags.present["reject"]:
			params["accept"] = !flags.bools["reject"]
		}
		method = "Bluetooth.PairingReply"
	case "pairing-cancel":
		if err := checkAllowed(nil); err != nil {
			return "", nil, err
		}
		if err := expectPos(1); err != nil {
			return "", nil, err
		}
		params["id"] = flags.positional[0]
		method = "Bluetooth.PairingCancel"
	default:
		return "", nil, fmt.Errorf("unknown action %q", action)
	}
	return method, params, nil
}

func bluetoothDiscoveryFilter(flags bluetoothFlags) (map[string]any, error) {
	transport := ""
	if flags.present["transport"] {
		transport = strings.ToLower(flags.values["transport"])
		switch transport {
		case "auto", "bredr", "le":
		default:
			return nil, fmt.Errorf("--transport must be auto, bredr, or le")
		}
	}
	if (transport == "" || transport == "auto") && len(flags.uuids) == 0 {
		return nil, nil
	}
	filter := make(map[string]any)
	if transport != "" && transport != "auto" {
		filter["transport"] = transport
	}
	if len(flags.uuids) > 0 {
		filter["uuids"] = append([]string(nil), flags.uuids...)
	}
	return filter, nil
}

func runBluetoothCLI(args []string, stdin io.Reader, stdout, stderr io.Writer) int {
	if len(args) == 0 || (len(args) == 1 && (args[0] == "help" || args[0] == "--help" || args[0] == "-h")) {
		fmt.Fprint(stdout, bluetoothUsage)
		return 0
	}
	method, params, err := parseBluetoothArgs(args)
	if err != nil {
		fmt.Fprintf(stderr, "axctl bluetooth: %v (see axctl bluetooth --help)\n", err)
		return 2
	}
	if args[0] == "pair" {
		return runBluetoothPair(params, stdin, stdout, stderr)
	}
	if args[0] == "devices" {
		if _, hasAdapter := params["adapter"]; !hasAdapter {
			return runBluetoothDevicesAll(stdout, stderr)
		}
	}
	resp, err := rpcCall(method, params, false)
	if err != nil {
		fmt.Fprintf(stderr, "axctl bluetooth: %v\n", err)
		return 1
	}
	if resp.Error != "" {
		fmt.Fprintf(stderr, "axctl bluetooth: %s\n", resp.Error)
		return 1
	}
	printBluetoothResult(stdout, resp.Result)
	return 0
}

func handleBluetoothCLI(args []string, stdin io.Reader, stdout, stderr io.Writer) int {
	return runBluetoothCLI(args, stdin, stdout, stderr)
}

func printBluetoothResult(stdout io.Writer, result json.RawMessage) {
	var s string
	if len(result) > 0 && result[0] == '"' && json.Unmarshal(result, &s) == nil {
		if s == "ok" {
			fmt.Fprintln(stdout, "Success")
		} else {
			fmt.Fprintln(stdout, s)
		}
		return
	}
	var buf bytes.Buffer
	if err := json.Indent(&buf, result, "", "  "); err != nil {
		fmt.Fprintln(stdout, string(result))
		return
	}
	fmt.Fprintln(stdout, buf.String())
}

func runBluetoothDevicesAll(stdout, stderr io.Writer) int {
	resp, err := rpcCall("Bluetooth.Adapters", map[string]any{}, false)
	if err != nil {
		fmt.Fprintf(stderr, "axctl bluetooth: %v\n", err)
		return 1
	}
	if resp.Error != "" {
		fmt.Fprintf(stderr, "axctl bluetooth: %s\n", resp.Error)
		return 1
	}
	var adapters []bluetooth.Adapter
	if err := json.Unmarshal(resp.Result, &adapters); err != nil {
		fmt.Fprintf(stderr, "axctl bluetooth: invalid adapters response: %v\n", err)
		return 1
	}
	combined := []json.RawMessage{}
	for _, adapter := range adapters {
		r, err := rpcCall("Bluetooth.Devices", map[string]any{"adapter": adapter.ID}, false)
		if err != nil {
			fmt.Fprintf(stderr, "axctl bluetooth: %v\n", err)
			return 1
		}
		if r.Error != "" {
			fmt.Fprintf(stderr, "axctl bluetooth: %s\n", r.Error)
			return 1
		}
		var devices []json.RawMessage
		if err := json.Unmarshal(r.Result, &devices); err != nil {
			fmt.Fprintf(stderr, "axctl bluetooth: invalid devices response: %v\n", err)
			return 1
		}
		combined = append(combined, devices...)
	}
	data, err := json.MarshalIndent(combined, "", "  ")
	if err != nil {
		fmt.Fprintf(stderr, "axctl bluetooth: %v\n", err)
		return 1
	}
	fmt.Fprintln(stdout, string(data))
	return 0
}

type bluetoothPairResult struct {
	resp daemonResponse
	err  error
}

func startBluetoothSubscription(done <-chan struct{}) (<-chan bluetooth.Event, net.Conn) {
	conn, err := dialDaemon(false)
	if err != nil {
		return nil, nil
	}
	req := map[string]any{"id": 1, "method": "System.Subscribe", "params": map[string]any{}}
	if err := json.NewEncoder(conn).Encode(req); err != nil {
		conn.Close()
		return nil, nil
	}
	events := make(chan bluetooth.Event, 16)
	go func() {
		defer close(events)
		dec := json.NewDecoder(conn)
		for {
			var msg struct {
				Method string          `json:"method"`
				Params json.RawMessage `json:"params"`
			}
			if err := dec.Decode(&msg); err != nil {
				return
			}
			if msg.Method != "Event.BluetoothPairingPrompt" && msg.Method != "Event.BluetoothPairingCanceled" {
				continue
			}
			var ev bluetooth.Event
			if err := json.Unmarshal(msg.Params, &ev); err != nil {
				continue
			}
			select {
			case events <- ev:
			case <-done:
				return
			}
		}
	}()
	return events, conn
}

func runBluetoothPair(params map[string]any, stdin io.Reader, stdout, stderr io.Writer) int {
	device := ""
	if value, ok := params["device"].(string); ok {
		device = value
	}
	var reader *bufio.Reader
	if stdin != nil {
		reader = bufio.NewReader(stdin)
	} else {
		reader = bufio.NewReader(bytes.NewReader(nil))
	}
	done := make(chan struct{})
	defer close(done)
	promptEvents, subConn := startBluetoothSubscription(done)
	if subConn != nil {
		defer subConn.Close()
	}
	pairCh := make(chan bluetoothPairResult, 1)
	go func() {
		resp, err := rpcCall("Bluetooth.Pair", params, false)
		pairCh <- bluetoothPairResult{resp: resp, err: err}
	}()

	handled := map[string]bool{}
	displayed := map[string]bool{}
	reply := func(replyParams map[string]any) {
		_, _ = rpcCall("Bluetooth.PairingReply", replyParams, false)
	}
	cancel := func(id string) {
		_, _ = rpcCall("Bluetooth.PairingCancel", map[string]any{"id": id}, false)
	}
	readLine := func() (string, error) {
		line, err := reader.ReadString('\n')
		return strings.TrimSpace(line), err
	}
	handlePrompt := func(prompt bluetooth.PairingPrompt) {
		switch prompt.Kind {
		case "pin-code-display":
			key := fmt.Sprintf("%s|%s|%d", prompt.ID, prompt.Kind, prompt.Entered)
			if displayed[key] {
				return
			}
			displayed[key] = true
			fmt.Fprintf(stdout, "PIN for %s (%s): %s\n", prompt.Device, prompt.Name, prompt.Pincode)
		case "passkey-display":
			key := fmt.Sprintf("%s|%s|%d", prompt.ID, prompt.Kind, prompt.Entered)
			if displayed[key] {
				return
			}
			displayed[key] = true
			var passkey uint32
			if prompt.Passkey != nil {
				passkey = *prompt.Passkey
			}
			fmt.Fprintf(stdout, "Passkey %06d for %s (%s) (%d entered)\n", passkey, prompt.Device, prompt.Name, prompt.Entered)
		case "pin-code-request":
			if handled[prompt.ID] {
				return
			}
			handled[prompt.ID] = true
			for attempt := 0; attempt < 2; attempt++ {
				fmt.Fprintf(stdout, "Enter PIN for %s (%s): ", prompt.Device, prompt.Name)
				line, readErr := readLine()
				if line == "" && readErr != nil {
					cancel(prompt.ID)
					return
				}
				if validBluetoothPIN(line) {
					reply(map[string]any{"id": prompt.ID, "pincode": line})
					return
				}
				if attempt == 0 {
					fmt.Fprintln(stdout, "Invalid PIN, try again.")
					continue
				}
				cancel(prompt.ID)
				return
			}
		case "passkey-request":
			if handled[prompt.ID] {
				return
			}
			handled[prompt.ID] = true
			fmt.Fprintf(stdout, "Enter passkey (0-999999) for %s (%s): ", prompt.Device, prompt.Name)
			line, readErr := readLine()
			if line == "" && readErr != nil {
				cancel(prompt.ID)
				return
			}
			n, parseErr := strconv.ParseUint(line, 10, 32)
			if parseErr != nil || n > 999999 {
				cancel(prompt.ID)
				return
			}
			reply(map[string]any{"id": prompt.ID, "passkey": uint32(n)})
		case "confirm-passkey":
			if handled[prompt.ID] {
				return
			}
			handled[prompt.ID] = true
			var passkey uint32
			if prompt.Passkey != nil {
				passkey = *prompt.Passkey
			}
			fmt.Fprintf(stdout, "Confirm passkey %06d for %s (%s)? [y/N]: ", passkey, prompt.Device, prompt.Name)
			line, _ := readLine()
			reply(map[string]any{"id": prompt.ID, "accept": isBluetoothYes(line)})
		case "authorize", "authorize-service":
			if handled[prompt.ID] {
				return
			}
			handled[prompt.ID] = true
			extra := ""
			if prompt.Kind == "authorize-service" && prompt.UUID != "" {
				extra = " service " + prompt.UUID
			}
			fmt.Fprintf(stdout, "Allow pairing%s for %s (%s)? [y/N]: ", extra, prompt.Device, prompt.Name)
			line, _ := readLine()
			reply(map[string]any{"id": prompt.ID, "accept": isBluetoothYes(line)})
		}
	}

	ticker := time.NewTicker(250 * time.Millisecond)
	defer ticker.Stop()
	for {
		select {
		case ev, ok := <-promptEvents:
			if !ok {
				promptEvents = nil
				continue
			}
			if ev.Type == "pairing-canceled" {
				deviceName := ev.Device
				name := ""
				if ev.Pairing != nil {
					deviceName = ev.Pairing.Device
					name = ev.Pairing.Name
				}
				if ev.Reason != "" {
					fmt.Fprintf(stderr, "Pairing canceled for %s (%s): %s\n", deviceName, name, ev.Reason)
				} else {
					fmt.Fprintf(stderr, "Pairing canceled for %s (%s)\n", deviceName, name)
				}
				continue
			}
			if ev.Pairing != nil {
				handlePrompt(*ev.Pairing)
			}
		case result := <-pairCh:
			if result.err != nil {
				fmt.Fprintf(stderr, "axctl bluetooth: %v\n", result.err)
				return 1
			}
			if result.resp.Error != "" {
				fmt.Fprintf(stderr, "axctl bluetooth: %s\n", result.resp.Error)
				return 1
			}
			fmt.Fprintf(stdout, "Paired %s\n", device)
			return 0
		case <-ticker.C:
			resp, err := rpcCall("Bluetooth.PairingPending", map[string]any{}, false)
			if err != nil || resp.Error != "" {
				continue
			}
			var pending []bluetooth.PairingPrompt
			if err := json.Unmarshal(resp.Result, &pending); err != nil {
				continue
			}
			for _, prompt := range pending {
				handlePrompt(prompt)
			}
		}
	}
}

func validBluetoothPIN(s string) bool {
	if len(s) == 0 || len(s) > 16 {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'A' || c > 'Z') && (c < 'a' || c > 'z') {
			return false
		}
	}
	return true
}

func isBluetoothYes(s string) bool {
	switch strings.ToLower(strings.TrimSpace(s)) {
	case "y", "yes":
		return true
	default:
		return false
	}
}
