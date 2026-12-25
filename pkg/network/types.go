package network

import "errors"

var (
	ErrUnsupported = errors.New("operation not supported by the available network backends")
	ErrUnavailable = errors.New("network backend unavailable")
	ErrPermission  = errors.New("permission denied for network operation")
	ErrNotFound    = errors.New("network resource not found")
)

type DeviceKind string

const (
	KindWiFi      DeviceKind = "wifi"
	KindEthernet  DeviceKind = "ethernet"
	KindBluetooth DeviceKind = "bluetooth"
	KindWWAN      DeviceKind = "wwan"
	KindBond      DeviceKind = "bond"
	KindBridge    DeviceKind = "bridge"
	KindTunnel    DeviceKind = "tunnel"
	KindLoopback  DeviceKind = "loopback"
	KindOther     DeviceKind = "other"
)

type Device struct {
	ID         string     `json:"id"`
	Index      int        `json:"index,omitempty"`
	Name       string     `json:"name"`
	Kind       DeviceKind `json:"kind"`
	LinkType   string     `json:"link_type,omitempty"`
	Backend    string     `json:"backend,omitempty"`
	BackendRef string     `json:"-"`
	Managed    bool       `json:"managed"`
	State      string     `json:"state,omitempty"`
	Connected  bool       `json:"connected"`
	Up         bool       `json:"up"`
	Carrier    bool       `json:"carrier"`
	MAC        string     `json:"mac,omitempty"`
	MTU        int        `json:"mtu,omitempty"`
	Addresses  []string   `json:"addresses,omitempty"`
	Gateway    string     `json:"gateway,omitempty"`
	DNS        []string   `json:"dns,omitempty"`
	SSID       string     `json:"ssid,omitempty"`
	BSSID      string     `json:"bssid,omitempty"`
	Signal     *int       `json:"signal,omitempty"`
	Frequency  int        `json:"frequency_mhz,omitempty"`
	Powered    *bool      `json:"powered,omitempty"`
	Driver     string     `json:"driver,omitempty"`
}

type Route struct {
	Destination string `json:"destination"`
	Gateway     string `json:"gateway,omitempty"`
	Device      string `json:"device,omitempty"`
	Metric      int    `json:"metric,omitempty"`
}

type AccessPoint struct {
	Device     string `json:"device"`
	SSID       string `json:"ssid"`
	BSSID      string `json:"bssid,omitempty"`
	Signal     int    `json:"signal"`
	SignalDBm  *int   `json:"signal_dbm,omitempty"`
	Frequency  int    `json:"frequency_mhz,omitempty"`
	Security   string `json:"security,omitempty"`
	Saved      bool   `json:"saved"`
	Connected  bool   `json:"connected"`
	Hidden     bool   `json:"hidden"`
	BackendRef string `json:"-"`
}

type ConnectionProfile struct {
	ID         string `json:"id"`
	UUID       string `json:"uuid,omitempty"`
	Name       string `json:"name"`
	Type       string `json:"type"`
	Backend    string `json:"backend"`
	BackendRef string `json:"-"`
	Device     string `json:"device,omitempty"`
	Active     bool   `json:"active"`
}

type Radio struct {
	ID      string `json:"id,omitempty"`
	Kind    string `json:"kind"`
	Name    string `json:"name,omitempty"`
	Device  string `json:"device,omitempty"`
	Powered bool   `json:"powered"`
	Hard    bool   `json:"hard_blocked,omitempty"`
	Backend string `json:"backend"`
}

type BackendStatus struct {
	Name         string `json:"name"`
	Available    bool   `json:"available"`
	Detail       string `json:"detail,omitempty"`
	Observer     bool   `json:"observer"`
	Controller   bool   `json:"controller"`
	WifiControl  bool   `json:"wifi_control"`
	ProfileCtrl  bool   `json:"profile_control"`
	RadioControl bool   `json:"radio_control"`
	Hotspot      bool   `json:"hotspot"`
}

type Status struct {
	State        string            `json:"state"`
	Disabled     bool              `json:"disabled"`
	Connectivity string            `json:"connectivity,omitempty"`
	Backends     []BackendStatus   `json:"backends"`
	Effective    map[string]string `json:"effective,omitempty"`
	Preferences  map[string]string `json:"preferences,omitempty"`
}

type Capabilities struct {
	Backends    []BackendStatus   `json:"backends"`
	Effective   map[string]string `json:"effective,omitempty"`
	Preferences map[string]string `json:"preferences,omitempty"`
}

type ConnectRequest struct {
	Device   string `json:"device"`
	SSID     string `json:"ssid"`
	BSSID    string `json:"bssid"`
	Password string `json:"password"`
	Hidden   bool   `json:"hidden"`
}

type HotspotRequest struct {
	Device   string `json:"device"`
	SSID     string `json:"ssid"`
	Password string `json:"password"`
}

type Event struct {
	Type    string `json:"type"`
	Device  string `json:"device,omitempty"`
	Backend string `json:"backend,omitempty"`
}
