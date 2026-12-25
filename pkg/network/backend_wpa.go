package network

import (
	"context"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync/atomic"
	"time"
)

type WPAOptions struct {
	ControlDir string
	RuntimeDir string
}

type wpaBackend struct {
	controlDir string
	runtimeDir string
	counter    atomic.Uint64
}

func NewWPASupplicantBackend(opts WPAOptions) *wpaBackend {
	dir := opts.ControlDir
	if dir == "" {
		dir = "/run/wpa_supplicant"
	}
	rt := opts.RuntimeDir
	if rt == "" {
		rt = os.Getenv("XDG_RUNTIME_DIR")
	}
	if rt == "" {
		rt = os.TempDir()
	}
	return &wpaBackend{controlDir: dir, runtimeDir: rt}
}

func (b *wpaBackend) Name() string { return BackendWPASupplicant }

func (b *wpaBackend) sockets() ([]string, error) {
	entries, err := os.ReadDir(b.controlDir)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, e := range entries {
		if e.Name() == "wpa_supplicant" {
			continue
		}
		out = append(out, filepath.Join(b.controlDir, e.Name()))
	}
	sort.Strings(out)
	return out, nil
}

func (b *wpaBackend) Probe(ctx context.Context) error {
	socks, err := b.sockets()
	if err != nil {
		return fmt.Errorf("%w: %s: %v", ErrUnavailable, b.controlDir, err)
	}
	if len(socks) == 0 {
		return fmt.Errorf("%w: no wpa_supplicant control sockets in %s", ErrUnavailable, b.controlDir)
	}
	for _, s := range socks {
		if _, err := b.request(ctx, s, "STATUS"); err == nil {
			return nil
		}
	}
	return fmt.Errorf("%w: wpa_supplicant control socket not accessible (permissions?)", ErrPermission)
}

func (b *wpaBackend) localPath(iface string) string {
	n := b.counter.Add(1)
	name := fmt.Sprintf("axctl-wpa-%d-%d-%s.sock", os.Getpid(), n, sanitizeSocketPart(filepath.Base(iface)))
	return filepath.Join(b.runtimeDir, name)
}

func sanitizeSocketPart(s string) string {
	return strings.Map(func(r rune) rune {
		if (r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9') || r == '-' || r == '_' {
			return r
		}
		return '_'
	}, s)
}

func (b *wpaBackend) dial(ctx context.Context, socketPath string) (net.Conn, string, error) {
	local := b.localPath(socketPath)
	_ = os.Remove(local)
	laddr, err := net.ResolveUnixAddr("unixgram", local)
	if err != nil {
		return nil, "", err
	}
	raddr, err := net.ResolveUnixAddr("unixgram", socketPath)
	if err != nil {
		return nil, "", err
	}
	conn, err := net.DialUnix("unixgram", laddr, raddr)
	if err != nil {
		_ = os.Remove(local)
		return nil, "", err
	}
	if deadline, ok := ctx.Deadline(); ok {
		_ = conn.SetDeadline(deadline)
	} else {
		_ = conn.SetDeadline(time.Now().Add(10 * time.Second))
	}
	return conn, local, nil
}

func (b *wpaBackend) request(ctx context.Context, socketPath, cmd string) (string, error) {
	conn, local, err := b.dial(ctx, socketPath)
	if err != nil {
		return "", err
	}
	defer func() {
		conn.Close()
		_ = os.Remove(local)
	}()
	if _, err := conn.Write([]byte(cmd)); err != nil {
		return "", err
	}
	buf := make([]byte, 8192)
	n, err := conn.Read(buf)
	if err != nil {
		return "", err
	}
	return string(buf[:n]), nil
}

func (b *wpaBackend) socketForDevice(device Device) string {
	if device.BackendRef != "" && strings.Contains(device.BackendRef, "/") {
		return device.BackendRef
	}
	if device.Name != "" {
		return filepath.Join(b.controlDir, device.Name)
	}
	return ""
}

func parseKeyValues(s string) map[string]string {
	out := map[string]string{}
	for _, line := range strings.Split(s, "\n") {
		k, v, ok := strings.Cut(line, "=")
		if ok {
			out[strings.TrimSpace(k)] = strings.TrimSpace(v)
		}
	}
	return out
}

func (b *wpaBackend) ListDevices(ctx context.Context) ([]Device, error) {
	if err := b.Probe(ctx); err != nil {
		return nil, err
	}
	socks, err := b.sockets()
	if err != nil {
		return nil, err
	}
	var out []Device
	for _, s := range socks {
		status, err := b.request(ctx, s, "STATUS")
		if err != nil {
			continue
		}
		m := parseKeyValues(status)
		state := m["wpa_state"]
		d := Device{
			ID:         filepath.Base(s),
			Name:       filepath.Base(s),
			Kind:       KindWiFi,
			Backend:    BackendWPASupplicant,
			BackendRef: s,
			Managed:    true,
			State:      strings.ToLower(state),
			Connected:  state == "COMPLETED",
			SSID:       m["ssid"],
			BSSID:      m["bssid"],
		}
		if f, err := strconv.Atoi(m["freq"]); err == nil {
			d.Frequency = f
		}
		if ip := m["ip_address"]; ip != "" {
			d.Addresses = []string{ip}
		}
		out = append(out, d)
	}
	return out, nil
}

type wpaNetwork struct {
	ID    string
	SSID  string
	BSSID string
	Flags string
}

func (b *wpaBackend) listNetworks(ctx context.Context, socket string) ([]wpaNetwork, error) {
	resp, err := b.request(ctx, socket, "LIST_NETWORKS")
	if err != nil {
		return nil, err
	}
	var out []wpaNetwork
	for _, line := range strings.Split(strings.TrimSpace(resp), "\n") {
		if line == "" || strings.HasPrefix(line, "network id") {
			continue
		}
		parts := strings.Fields(line)
		if len(parts) < 2 {
			continue
		}
		n := wpaNetwork{ID: parts[0], SSID: parts[1]}
		if len(parts) > 2 {
			n.BSSID = parts[2]
		}
		if len(parts) > 3 {
			n.Flags = parts[3]
		}
		out = append(out, n)
	}
	return out, nil
}

func (b *wpaBackend) scanResults(ctx context.Context, socket string) ([]AccessPoint, error) {
	resp, err := b.request(ctx, socket, "SCAN_RESULTS")
	if err != nil {
		return nil, err
	}
	devName := filepath.Base(socket)
	var out []AccessPoint
	for _, line := range strings.Split(strings.TrimSpace(resp), "\n") {
		if line == "" || strings.HasPrefix(line, "bssid") {
			continue
		}
		rest := line
		var fields [4]string
		for i := 0; i < 4; i++ {
			rest = strings.TrimLeft(rest, " \t")
			idx := strings.IndexAny(rest, " \t")
			if idx < 0 {
				fields[i] = rest
				rest = ""
				break
			}
			fields[i] = rest[:idx]
			rest = rest[idx:]
		}
		ssid := strings.TrimSpace(rest)
		freq, _ := strconv.Atoi(fields[1])
		sigDBm, _ := strconv.Atoi(fields[2])
		ap := AccessPoint{
			Device:    devName,
			SSID:      ssid,
			BSSID:     fields[0],
			Frequency: freq,
			Signal:    dbmToPercent(sigDBm),
			Security:  wpaSecurity(fields[3]),
			Hidden:    ssid == "",
		}
		if sigDBm != 0 {
			v := sigDBm
			ap.SignalDBm = &v
		}
		out = append(out, ap)
	}
	return out, nil
}

func wpaSecurity(flags string) string {
	switch {
	case strings.Contains(flags, "WPA2-EAP"), strings.Contains(flags, "WPA-EAP"):
		return "wpa-eap"
	case strings.Contains(flags, "WPA2-PSK"):
		return "wpa2-psk"
	case strings.Contains(flags, "WPA-PSK"):
		return "wpa-psk"
	case strings.Contains(flags, "WEP"):
		return "wep"
	case flags == "" || strings.Contains(flags, "[ESS]"):
		return "open"
	default:
		return "unknown"
	}
}

func (b *wpaBackend) AccessPoints(ctx context.Context, device Device, scan bool) ([]AccessPoint, error) {
	socket := b.socketForDevice(device)
	if socket == "" {
		return nil, fmt.Errorf("%w: no wpa_supplicant socket for device %s", ErrUnavailable, device.Name)
	}
	if scan {
		resp, err := b.request(ctx, socket, "SCAN")
		if err != nil {
			return nil, err
		}
		if strings.HasPrefix(strings.TrimSpace(resp), "FAIL") {
			return nil, fmt.Errorf("%w: wpa_supplicant SCAN failed: %s", ErrPermission, strings.TrimSpace(resp))
		}
		deadline := time.Now().Add(8 * time.Second)
		var aps []AccessPoint
		for time.Now().Before(deadline) {
			if ctx.Err() != nil {
				return nil, ctx.Err()
			}
			aps, err = b.scanResults(ctx, socket)
			if err == nil && len(aps) > 0 {
				break
			}
			select {
			case <-ctx.Done():
				return nil, ctx.Err()
			case <-time.After(400 * time.Millisecond):
			}
		}
		_ = aps
	}
	aps, err := b.scanResults(ctx, socket)
	if err != nil {
		return nil, err
	}
	saved := map[string]bool{}
	if nets, err := b.listNetworks(ctx, socket); err == nil {
		for _, n := range nets {
			saved[n.SSID] = true
		}
	}
	for i := range aps {
		aps[i].Saved = saved[aps[i].SSID]
		if device.BSSID != "" && aps[i].BSSID == device.BSSID {
			aps[i].Connected = true
		}
	}
	return aps, nil
}

func wpaQuote(s string) string {
	s = strings.ReplaceAll(s, "\\", "\\\\")
	s = strings.ReplaceAll(s, "\"", "\\\"")
	return "\"" + s + "\""
}

func wpaOK(resp string, err error) error {
	if err != nil {
		return err
	}
	if strings.HasPrefix(strings.TrimSpace(resp), "FAIL") {
		return fmt.Errorf("wpa_supplicant command failed: %s", strings.TrimSpace(resp))
	}
	return nil
}

func (b *wpaBackend) ConnectWifi(ctx context.Context, device Device, req ConnectRequest) error {
	socket := b.socketForDevice(device)
	if socket == "" {
		return fmt.Errorf("%w: no wpa_supplicant socket for device %s", ErrUnavailable, device.Name)
	}
	nets, err := b.listNetworks(ctx, socket)
	if err != nil {
		return err
	}
	for _, n := range nets {
		if n.SSID == req.SSID {
			if resp, err := b.request(ctx, socket, "ENABLE_NETWORK "+n.ID); wpaOK(resp, err) != nil {
				return wpaOK(resp, err)
			}
			resp, err := b.request(ctx, socket, "SELECT_NETWORK "+n.ID)
			return wpaOK(resp, err)
		}
	}
	if req.Password == "" {
		aps, _ := b.scanResults(ctx, socket)
		for _, ap := range aps {
			if ap.SSID == req.SSID && ap.Security != "open" && !req.Hidden {
				return fmt.Errorf("%w: no saved wpa_supplicant network for %q and a password is required", ErrUnsupported, req.SSID)
			}
		}
		if !req.Hidden && len(aps) > 0 {
			found := false
			for _, ap := range aps {
				if ap.SSID == req.SSID {
					found = true
				}
			}
			if !found {
				return fmt.Errorf("%w: network %q not found; run a scan first", ErrNotFound, req.SSID)
			}
		}
	}
	resp, err := b.request(ctx, socket, "ADD_NETWORK")
	if err := wpaOK(resp, err); err != nil {
		return err
	}
	id := strings.TrimSpace(resp)
	if _, err := strconv.Atoi(id); err != nil {
		return fmt.Errorf("unexpected ADD_NETWORK reply %q", resp)
	}
	steps := []string{
		"SET_NETWORK " + id + " ssid " + wpaQuote(req.SSID),
	}
	if req.Password != "" {
		steps = append(steps, "SET_NETWORK "+id+" psk "+wpaQuote(req.Password))
	} else {
		steps = append(steps, "SET_NETWORK "+id+" key_mgmt NONE")
	}
	for _, step := range steps {
		resp, err := b.request(ctx, socket, step)
		if err := wpaOK(resp, err); err != nil {
			return err
		}
	}
	resp, err = b.request(ctx, socket, "SELECT_NETWORK "+id)
	return wpaOK(resp, err)
}

func (b *wpaBackend) DisconnectDevice(ctx context.Context, device Device) error {
	socket := b.socketForDevice(device)
	if socket == "" {
		return fmt.Errorf("%w: no wpa_supplicant socket for device %s", ErrUnavailable, device.Name)
	}
	resp, err := b.request(ctx, socket, "DISCONNECT")
	return wpaOK(resp, err)
}

func (b *wpaBackend) ForgetWifi(ctx context.Context, device Device, ssid string) error {
	socket := b.socketForDevice(device)
	if socket == "" {
		return fmt.Errorf("%w: no wpa_supplicant socket for device %s", ErrUnavailable, device.Name)
	}
	nets, err := b.listNetworks(ctx, socket)
	if err != nil {
		return err
	}
	for _, n := range nets {
		if n.SSID == ssid || n.ID == ssid {
			resp, err := b.request(ctx, socket, "REMOVE_NETWORK "+n.ID)
			return wpaOK(resp, err)
		}
	}
	return fmt.Errorf("%w: no saved wpa_supplicant network for %q", ErrNotFound, ssid)
}

func (b *wpaBackend) Profiles(ctx context.Context) ([]ConnectionProfile, error) {
	socks, err := b.sockets()
	if err != nil {
		return nil, err
	}
	var out []ConnectionProfile
	for _, s := range socks {
		nets, err := b.listNetworks(ctx, s)
		if err != nil {
			continue
		}
		status := map[string]string{}
		if resp, err := b.request(ctx, s, "STATUS"); err == nil {
			status = parseKeyValues(resp)
		}
		for _, n := range nets {
			out = append(out, ConnectionProfile{
				ID:         n.ID,
				Name:       n.SSID,
				Type:       "802-11-wireless",
				Backend:    BackendWPASupplicant,
				BackendRef: s + "|" + n.ID,
				Device:     filepath.Base(s),
				Active:     status["ssid"] == n.SSID && status["wpa_state"] == "COMPLETED",
			})
		}
	}
	return out, nil
}

func splitWPARef(ref string) (socket, id string, ok bool) {
	socket, id, ok = strings.Cut(ref, "|")
	return socket, id, ok
}

func (b *wpaBackend) ActivateProfile(ctx context.Context, profile ConnectionProfile) error {
	socket, id, ok := splitWPARef(profile.BackendRef)
	if !ok {
		return fmt.Errorf("%w: invalid wpa_supplicant profile reference %q", ErrUnavailable, profile.BackendRef)
	}
	if resp, err := b.request(ctx, socket, "ENABLE_NETWORK "+id); wpaOK(resp, err) != nil {
		return wpaOK(resp, err)
	}
	resp, err := b.request(ctx, socket, "SELECT_NETWORK "+id)
	return wpaOK(resp, err)
}

func (b *wpaBackend) DeactivateProfile(ctx context.Context, profile ConnectionProfile) error {
	socket, _, ok := splitWPARef(profile.BackendRef)
	if !ok {
		socket = b.socketForDevice(Device{Name: profile.Device})
	}
	resp, err := b.request(ctx, socket, "DISCONNECT")
	return wpaOK(resp, err)
}

func (b *wpaBackend) Watch(ctx context.Context, emit func(Event)) error {
	socks, err := b.sockets()
	if err != nil {
		return fmt.Errorf("%w: %v", ErrUnavailable, err)
	}
	if len(socks) == 0 {
		return fmt.Errorf("%w: no wpa_supplicant control sockets", ErrUnavailable)
	}
	errCh := make(chan error, len(socks))
	for _, s := range socks {
		go func(socket string) {
			errCh <- b.watchSocket(ctx, socket, emit)
		}(s)
	}
	select {
	case <-ctx.Done():
		return ctx.Err()
	case err := <-errCh:
		return err
	}
}

func (b *wpaBackend) watchSocket(ctx context.Context, socket string, emit func(Event)) error {
	conn, local, err := b.dial(ctx, socket)
	if err != nil {
		return err
	}
	defer func() {
		conn.Close()
		_ = os.Remove(local)
	}()
	resp, err := b.requestOnConn(conn, "ATTACH")
	if err != nil {
		return err
	}
	if strings.TrimSpace(resp) != "OK" {
		return fmt.Errorf("%w: wpa_supplicant ATTACH refused", ErrPermission)
	}
	defer func() { _, _ = b.requestOnConn(conn, "DETACH") }()
	buf := make([]byte, 4096)
	for {
		if deadline, ok := ctx.Deadline(); ok {
			_ = conn.SetDeadline(deadline)
		} else {
			_ = conn.SetDeadline(time.Now().Add(30 * time.Second))
		}
		n, err := conn.Read(buf)
		if err != nil {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			if ne, ok := err.(net.Error); ok && ne.Timeout() {
				continue
			}
			return err
		}
		msg := string(buf[:n])
		typ := "device-changed"
		switch {
		case strings.Contains(msg, "CTRL-EVENT-SCAN-RESULTS"):
			typ = "wifi-scan-done"
		case strings.Contains(msg, "CTRL-EVENT-CONNECTED"), strings.Contains(msg, "CTRL-EVENT-DISCONNECTED"):
			typ = "connection-changed"
		}
		emit(Event{Type: typ, Device: filepath.Base(socket), Backend: BackendWPASupplicant})
	}
}

func (b *wpaBackend) requestOnConn(conn net.Conn, cmd string) (string, error) {
	if _, err := conn.Write([]byte(cmd)); err != nil {
		return "", err
	}
	buf := make([]byte, 8192)
	n, err := conn.Read(buf)
	if err != nil {
		return "", err
	}
	return string(buf[:n]), nil
}
