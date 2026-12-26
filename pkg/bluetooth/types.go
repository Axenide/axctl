package bluetooth

import "errors"

var (
	ErrUnavailable     = errors.New("bluetooth backend unavailable")
	ErrUnsupported     = errors.New("operation not supported by the available bluetooth backends")
	ErrPermission      = errors.New("permission denied for bluetooth operation")
	ErrNotFound        = errors.New("bluetooth resource not found")
	ErrInvalidArgument = errors.New("invalid bluetooth argument")
	ErrInProgress      = errors.New("bluetooth operation already in progress")
	ErrCanceled        = errors.New("bluetooth operation canceled")
)

type Adapter struct {
	ID                  string   `json:"id"`
	Path                string   `json:"path"`
	Address             string   `json:"address"`
	AddressType         string   `json:"address_type"`
	Name                string   `json:"name"`
	Alias               string   `json:"alias"`
	Class               uint32   `json:"class"`
	Powered             bool     `json:"powered"`
	Discoverable        bool     `json:"discoverable"`
	Pairable            bool     `json:"pairable"`
	DiscoverableTimeout uint32   `json:"discoverable_timeout"`
	PairableTimeout     uint32   `json:"pairable_timeout"`
	Connectable         bool     `json:"connectable"`
	Discovering         bool     `json:"discovering"`
	PowerState          string   `json:"power_state,omitempty"`
	Manufacturer        string   `json:"manufacturer,omitempty"`
	Version             string   `json:"version,omitempty"`
	UUIDs               []string `json:"uuids,omitempty"`
}

type Device struct {
	ID                string   `json:"id"`
	Address           string   `json:"address"`
	Adapter           string   `json:"adapter"`
	Path              string   `json:"path"`
	AddressType       string   `json:"address_type"`
	Name              string   `json:"name"`
	Alias             string   `json:"alias"`
	Icon              string   `json:"icon"`
	Class             uint32   `json:"class"`
	Appearance        uint32   `json:"appearance"`
	Paired            bool     `json:"paired"`
	Bonded            bool     `json:"bonded"`
	Connected         bool     `json:"connected"`
	Trusted           bool     `json:"trusted"`
	Blocked           bool     `json:"blocked"`
	WakeAllowed       bool     `json:"wake_allowed"`
	LegacyPairing     bool     `json:"legacy_pairing"`
	ServicesResolved  bool     `json:"services_resolved"`
	Connectable       bool     `json:"connectable"`
	UUIDs             []string `json:"uuids,omitempty"`
	RSSI              *int16   `json:"rssi,omitempty"`
	TxPower           *int16   `json:"tx_power,omitempty"`
	BatteryPercentage *int     `json:"battery_percentage,omitempty"`
	BatterySource     string   `json:"battery_source,omitempty"`
}

type AdapterSetRequest struct {
	Adapter             string  `json:"adapter"`
	Alias               *string `json:"alias,omitempty"`
	Powered             *bool   `json:"powered,omitempty"`
	Discoverable        *bool   `json:"discoverable,omitempty"`
	DiscoverableTimeout *uint32 `json:"discoverable_timeout,omitempty"`
	Pairable            *bool   `json:"pairable,omitempty"`
	PairableTimeout     *uint32 `json:"pairable_timeout,omitempty"`
	Connectable         *bool   `json:"connectable,omitempty"`
}

type DeviceSetRequest struct {
	Adapter     string  `json:"adapter"`
	Device      string  `json:"device"`
	Alias       *string `json:"alias,omitempty"`
	Trusted     *bool   `json:"trusted,omitempty"`
	Blocked     *bool   `json:"blocked,omitempty"`
	WakeAllowed *bool   `json:"wake_allowed,omitempty"`
}

type DiscoveryFilter struct {
	Transport     string   `json:"transport,omitempty"`
	UUIDs         []string `json:"uuids,omitempty"`
	RSSI          *int16   `json:"rssi,omitempty"`
	Pathloss      *int16   `json:"pathloss,omitempty"`
	DuplicateData *bool    `json:"duplicate_data,omitempty"`
	Discoverable  *bool    `json:"discoverable,omitempty"`
	Pattern       string   `json:"pattern,omitempty"`
}

type PairingPrompt struct {
	ID        string  `json:"id"`
	Kind      string  `json:"kind"`
	Adapter   string  `json:"adapter"`
	Device    string  `json:"device"`
	Name      string  `json:"name"`
	Pincode   string  `json:"pincode,omitempty"`
	Passkey   *uint32 `json:"passkey,omitempty"`
	Entered   uint16  `json:"entered"`
	UUID      string  `json:"uuid,omitempty"`
	ExpiresAt int64   `json:"expires_at"`
}

type ReplyRequest struct {
	ID      string  `json:"id"`
	Accept  *bool   `json:"accept,omitempty"`
	Pincode string  `json:"pincode,omitempty"`
	Passkey *uint32 `json:"passkey,omitempty"`
}

type BackendStatus struct {
	Name      string `json:"name"`
	Available bool   `json:"available"`
	Detail    string `json:"detail,omitempty"`
}

type Status struct {
	State           string          `json:"state"`
	Disabled        bool            `json:"disabled"`
	Detail          string          `json:"detail,omitempty"`
	Backend         string          `json:"backend,omitempty"`
	AgentRegistered bool            `json:"agent_registered"`
	AgentCapability string          `json:"agent_capability,omitempty"`
	Adapters        []Adapter       `json:"adapters"`
	Backends        []BackendStatus `json:"backends"`
}

type Capabilities struct {
	Backend         string          `json:"backend,omitempty"`
	Backends        []BackendStatus `json:"backends"`
	AgentCapability string          `json:"agent_capability,omitempty"`
	MultiAdapter    bool            `json:"multi_adapter"`
	Discovery       bool            `json:"discovery"`
	PairingAgent    bool            `json:"pairing_agent"`
	Connect         bool            `json:"connect"`
	Profiles        bool            `json:"profiles"`
	Battery         bool            `json:"battery"`
}

type Event struct {
	Type    string         `json:"type"`
	Action  string         `json:"action,omitempty"`
	Adapter string         `json:"adapter,omitempty"`
	Device  string         `json:"device,omitempty"`
	Pairing *PairingPrompt `json:"pairing,omitempty"`
	Reason  string         `json:"reason,omitempty"`
	Backend string         `json:"backend,omitempty"`
}

type Snapshot struct {
	Adapters []Adapter `json:"adapters"`
	Devices  []Device  `json:"devices"`
}
