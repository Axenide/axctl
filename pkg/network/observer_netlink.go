package network

import (
	"context"
	"fmt"
	"net"
	"sort"
	"strings"
	"sync"

	"github.com/mdlayher/wifi"
	"github.com/vishvananda/netlink"
)

type netlinkObserver struct {
	mu         sync.Mutex
	wifiClient *wifi.Client
	wifiErr    error
	wifiInit   bool
}

func newNetlinkObserver() *netlinkObserver { return &netlinkObserver{} }

func (o *netlinkObserver) Name() string { return BackendNetlink }

func (o *netlinkObserver) wifiConn() (*wifi.Client, error) {
	o.mu.Lock()
	defer o.mu.Unlock()
	if !o.wifiInit {
		o.wifiInit = true
		o.wifiClient, o.wifiErr = wifi.New()
	}
	return o.wifiClient, o.wifiErr
}

func (o *netlinkObserver) Close() error {
	o.mu.Lock()
	defer o.mu.Unlock()
	if o.wifiClient != nil {
		return o.wifiClient.Close()
	}
	return nil
}

func (o *netlinkObserver) Snapshot(ctx context.Context) ([]Device, []Route, error) {
	links, err := netlink.LinkList()
	if err != nil {
		return nil, nil, err
	}
	addrs, _ := netlink.AddrList(nil, netlink.FAMILY_ALL)
	routesRaw, _ := netlink.RouteList(nil, netlink.FAMILY_ALL)

	wifiNames := map[string]bool{}
	freqByName := map[string]int{}
	if wc, err := o.wifiConn(); err == nil && wc != nil {
		if ifaces, err := wc.Interfaces(); err == nil {
			for _, ifi := range ifaces {
				wifiNames[ifi.Name] = true
				freqByName[ifi.Name] = ifi.Frequency
			}
		}
	}

	byIndex := map[int]*Device{}
	var devices []Device
	for _, l := range links {
		a := l.Attrs()
		d := Device{
			ID:       a.Name,
			Index:    a.Index,
			Name:     a.Name,
			LinkType: l.Type(),
			Up:       a.Flags&net.FlagUp != 0,
			Carrier:  isCarrier(a),
			MAC:      hardwareString(a.HardwareAddr),
			MTU:      a.MTU,
			Kind:     inferKind(a.Name, l.Type(), a.Flags, wifiNames[a.Name]),
			State:    operStateString(a.OperState),
		}
		if wifiNames[a.Name] {
			d.Frequency = freqByName[a.Name]
		}
		da := d
		byIndex[a.Index] = &da
		devices = append(devices, d)
	}
	for i := range devices {
		byIndex[devices[i].Index] = &devices[i]
	}
	for _, ad := range addrs {
		if ad.IPNet == nil {
			continue
		}
		if d, ok := byIndex[ad.LinkIndex]; ok {
			d.Addresses = append(d.Addresses, ad.IPNet.String())
		}
	}
	var routes []Route
	for _, r := range routesRaw {
		if r.Table != 254 && r.Dst != nil {
		}
		dest := "default"
		if r.Dst != nil {
			dest = r.Dst.String()
		}
		devName := ""
		if d, ok := byIndex[r.LinkIndex]; ok {
			devName = d.Name
		}
		routes = append(routes, Route{
			Destination: dest,
			Gateway:     ipString(r.Gw),
			Device:      devName,
			Metric:      r.Priority,
		})
	}
	if devices == nil {
		devices = []Device{}
	}
	if routes == nil {
		routes = []Route{}
	}
	sort.Slice(routes, func(i, j int) bool {
		if routes[i].Destination == "default" && routes[j].Destination != "default" {
			return true
		}
		return routes[i].Destination < routes[j].Destination
	})
	return devices, routes, nil
}

func hardwareString(h net.HardwareAddr) string {
	if len(h) == 0 {
		return ""
	}
	return h.String()
}

func ipString(ip net.IP) string {
	if ip == nil {
		return ""
	}
	return ip.String()
}

func inferKind(name, linkType string, flags net.Flags, isWifi bool) DeviceKind {
	if name == "lo" || flags&net.FlagLoopback != 0 {
		return KindLoopback
	}
	if isWifi {
		return KindWiFi
	}
	switch strings.ToLower(linkType) {
	case "wireless", "wlan":
		return KindWiFi
	case "bond":
		return KindBond
	case "bridge":
		return KindBridge
	case "tun", "tap", "wireguard", "vxlan", "veth", "ipip", "sit", "gre", "gretap":
		return KindTunnel
	case "vlan":
		return KindEthernet
	case "device", "ether", "ethernet":
		return KindEthernet
	}
	if strings.HasPrefix(name, "wlan") || strings.HasPrefix(name, "wl") {
		return KindWiFi
	}
	if strings.HasPrefix(name, "eth") || strings.HasPrefix(name, "en") || strings.HasPrefix(name, "bond") {
		if strings.HasPrefix(name, "bond") {
			return KindBond
		}
		return KindEthernet
	}
	return KindOther
}

func isCarrier(a *netlink.LinkAttrs) bool {
	if a == nil {
		return false
	}
	if a.RawFlags&0x8 != 0 {
		return true
	}
	s := strings.ToLower(a.OperState.String())
	return s == "up" || s == "unknown"
}

func operStateString(s netlink.LinkOperState) string {
	v := strings.ToLower(s.String())
	if v == "<nil>" || v == "unknown" && false {
		return v
	}
	return v
}

func (o *netlinkObserver) CachedAccessPoints(ctx context.Context, device string) ([]AccessPoint, error) {
	wc, err := o.wifiConn()
	if err != nil || wc == nil {
		if err != nil {
			return nil, fmt.Errorf("%w: nl80211: %v", ErrUnavailable, err)
		}
		return nil, fmt.Errorf("%w: nl80211 unavailable", ErrUnavailable)
	}
	ifaces, err := wc.Interfaces()
	if err != nil {
		return nil, err
	}
	var out []AccessPoint
	for _, ifi := range ifaces {
		if device != "" && ifi.Name != device {
			continue
		}
		bsss, err := wc.AccessPoints(ifi)
		if err != nil {
			continue
		}
		for _, b := range bsss {
			out = append(out, bssToAccessPoint(ifi.Name, b))
		}
	}
	if out == nil {
		out = []AccessPoint{}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Signal > out[j].Signal })
	return out, nil
}

func bssToAccessPoint(device string, b *wifi.BSS) AccessPoint {
	signal := int(b.SignalUnspecified)
	var dbm *int
	if b.Signal != 0 {
		v := int(b.Signal / 100)
		dbm = &v
		if signal == 0 {
			signal = dbmToPercent(v)
		}
	}
	ap := AccessPoint{
		Device:    device,
		SSID:      b.SSID,
		BSSID:     b.BSSID.String(),
		Signal:    signal,
		SignalDBm: dbm,
		Frequency: b.Frequency,
		Security:  "unknown",
	}
	if b.BSSID == nil {
		ap.BSSID = ""
	}
	return ap
}

func dbmToPercent(dbm int) int {
	p := 2 * (dbm + 100)
	if p < 0 {
		return 0
	}
	if p > 100 {
		return 100
	}
	return p
}

func (o *netlinkObserver) ScanAccessPoints(ctx context.Context, device string) error {
	wc, err := o.wifiConn()
	if err != nil || wc == nil {
		if err != nil {
			return fmt.Errorf("%w: nl80211: %v", ErrUnavailable, err)
		}
		return fmt.Errorf("%w: nl80211 unavailable", ErrUnavailable)
	}
	ifaces, err := wc.Interfaces()
	if err != nil {
		return err
	}
	for _, ifi := range ifaces {
		if device != "" && ifi.Name != device {
			continue
		}
		if err := wc.Scan(ctx, ifi); err != nil {
			return fmt.Errorf("%w: nl80211 scan: %v", ErrPermission, err)
		}
		return nil
	}
	return fmt.Errorf("%w: wifi interface %q", ErrNotFound, device)
}

func (o *netlinkObserver) Watch(ctx context.Context, emit func(Event)) error {
	linkCh := make(chan netlink.LinkUpdate, 16)
	addrCh := make(chan netlink.AddrUpdate, 16)
	done := make(chan struct{})
	go func() {
		<-ctx.Done()
		close(done)
	}()
	if err := netlink.LinkSubscribe(linkCh, done); err != nil {
		return err
	}
	if err := netlink.AddrSubscribe(addrCh, done); err != nil {
		return err
	}
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case u := <-linkCh:
			name := ""
			if u.Link != nil && u.Link.Attrs() != nil {
				name = u.Link.Attrs().Name
			}
			emit(Event{Type: "device-changed", Device: name, Backend: BackendNetlink})
		case <-addrCh:
			emit(Event{Type: "device-changed", Backend: BackendNetlink})
		}
	}
}
