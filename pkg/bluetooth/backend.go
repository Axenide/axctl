package bluetooth

import "context"

type Backend interface{ Name() string }

type snapshotBackend interface {
	Backend
	Snapshot(ctx context.Context) (*Snapshot, error)
}

type watchBackend interface {
	Backend
	Watch(ctx context.Context, emit func(Event)) error
}

type adapterController interface {
	Backend
	SetAdapter(ctx context.Context, adapterID string, req AdapterSetRequest) error
	StartDiscovery(ctx context.Context, adapterID string, filter *DiscoveryFilter) error
	StopDiscovery(ctx context.Context, adapterID string) error
	DiscoveryFilters(ctx context.Context, adapterID string) ([]string, error)
	RemoveDevice(ctx context.Context, adapterID, deviceAddress string) error
}

type deviceController interface {
	Backend
	Pair(ctx context.Context, adapterID, deviceAddress string) error
	CancelPairing(ctx context.Context, adapterID, deviceAddress string) error
	Connect(ctx context.Context, adapterID, deviceAddress string) error
	Disconnect(ctx context.Context, adapterID, deviceAddress string) error
	ConnectProfile(ctx context.Context, adapterID, deviceAddress, uuid string) error
	DisconnectProfile(ctx context.Context, adapterID, deviceAddress, uuid string) error
	SetDevice(ctx context.Context, adapterID, deviceAddress string, req DeviceSetRequest) error
}

type agentBackend interface {
	Backend
	SetAgentHandler(handler AgentHandler, capability string)
	StartAgent(ctx context.Context) error
	StopAgent(ctx context.Context) error
	AgentRegistered() bool
	SetAgentCapability(ctx context.Context, capability string) error
}

type AgentHandler interface {
	RequestPinCode(devicePath string) (string, error)
	DisplayPinCode(devicePath, pincode string) error
	RequestPasskey(devicePath string) (uint32, error)
	DisplayPasskey(devicePath string, passkey uint32, entered uint16) error
	RequestConfirmation(devicePath string, passkey uint32) error
	RequestAuthorization(devicePath string) error
	AuthorizeService(devicePath, uuid string) error
	AgentCanceled()
	AgentReleased()
}
