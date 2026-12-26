package bluetooth

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"sync"
	"testing"
	"time"
)

const testMAC = "AA:BB:CC:DD:EE:FF"
const testPath = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF"

func boolPtr(v bool) *bool    { return &v }
func strPtr(v string) *string { return &v }
func u32Ptr(v uint32) *uint32 { return &v }

type fakeBackend struct {
	mu                   sync.Mutex
	snap                 *Snapshot
	snapErr              error
	snapCalls            int
	handler              AgentHandler
	capability           string
	agentStarted         bool
	registered           bool
	pairHook             func(handler AgentHandler, devicePath string) error
	startDiscCalls       int
	stopDiscCalls        int
	adapterSetCalls      int
	lastPairAdapter      string
	lastPairAddress      string
	lastDeviceSetAddress string
	removedAddress       string
	connectProfileUUID   string
}

func (f *fakeBackend) Name() string { return "bluez" }

func (f *fakeBackend) Snapshot(ctx context.Context) (*Snapshot, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.snapCalls++
	if f.snapErr != nil {
		return nil, f.snapErr
	}
	if f.snap == nil {
		return &Snapshot{Adapters: []Adapter{}, Devices: []Device{}}, nil
	}
	out := &Snapshot{
		Adapters: append([]Adapter{}, f.snap.Adapters...),
		Devices:  append([]Device{}, f.snap.Devices...),
	}
	return out, nil
}

func (f *fakeBackend) SetAgentHandler(handler AgentHandler, capability string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.handler = handler
	f.capability = capability
}

func (f *fakeBackend) StartAgent(ctx context.Context) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.agentStarted = true
	f.registered = true
	return nil
}

func (f *fakeBackend) StopAgent(ctx context.Context) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.registered = false
	return nil
}

func (f *fakeBackend) AgentRegistered() bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.registered
}

func (f *fakeBackend) SetAgentCapability(ctx context.Context, capability string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.capability = capability
	return nil
}

func (f *fakeBackend) SetAdapter(ctx context.Context, adapterID string, req AdapterSetRequest) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.adapterSetCalls++
	return nil
}

func (f *fakeBackend) StartDiscovery(ctx context.Context, adapterID string, filter *DiscoveryFilter) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.startDiscCalls++
	return nil
}

func (f *fakeBackend) StopDiscovery(ctx context.Context, adapterID string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.stopDiscCalls++
	return nil
}

func (f *fakeBackend) DiscoveryFilters(ctx context.Context, adapterID string) ([]string, error) {
	return []string{"UUIDs", "RSSI"}, nil
}

func (f *fakeBackend) RemoveDevice(ctx context.Context, adapterID, deviceAddress string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.removedAddress = deviceAddress
	return nil
}

func (f *fakeBackend) Pair(ctx context.Context, adapterID, deviceAddress string) error {
	f.mu.Lock()
	f.lastPairAdapter = adapterID
	f.lastPairAddress = deviceAddress
	hook := f.pairHook
	handler := f.handler
	f.mu.Unlock()
	if hook != nil {
		path := "/org/bluez/" + adapterID + "/dev_" + strings.ReplaceAll(strings.ToUpper(deviceAddress), ":", "_")
		return hook(handler, path)
	}
	return nil
}

func (f *fakeBackend) CancelPairing(ctx context.Context, adapterID, deviceAddress string) error {
	return nil
}
func (f *fakeBackend) Connect(ctx context.Context, adapterID, deviceAddress string) error {
	return nil
}
func (f *fakeBackend) Disconnect(ctx context.Context, adapterID, deviceAddress string) error {
	return nil
}
func (f *fakeBackend) ConnectProfile(ctx context.Context, adapterID, deviceAddress, uuid string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.connectProfileUUID = uuid
	return nil
}
func (f *fakeBackend) DisconnectProfile(ctx context.Context, adapterID, deviceAddress, uuid string) error {
	return nil
}
func (f *fakeBackend) SetDevice(ctx context.Context, adapterID, deviceAddress string, req DeviceSetRequest) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.lastDeviceSetAddress = deviceAddress
	return nil
}

func testAdapter(id, addr string) Adapter {
	return Adapter{ID: id, Path: "/org/bluez/" + id, Address: addr, Name: "Adapter " + id, Powered: true}
}

func testDevice(adapterID, addr, name string) Device {
	upper := strings.ToUpper(addr)
	return Device{
		ID:      adapterID + "/" + upper,
		Address: upper,
		Adapter: adapterID,
		Path:    "/org/bluez/" + adapterID + "/dev_" + strings.ReplaceAll(upper, ":", "_"),
		Name:    name,
		Paired:  false,
	}
}

func singleAdapterFake() *fakeBackend {
	return &fakeBackend{snap: &Snapshot{
		Adapters: []Adapter{testAdapter("hci0", "00:11:22:33:44:55")},
		Devices:  []Device{testDevice("hci0", testMAC, "Headphones")},
	}}
}

func twoAdapterFake() *fakeBackend {
	return &fakeBackend{snap: &Snapshot{
		Adapters: []Adapter{
			testAdapter("hci0", "00:11:22:33:44:55"),
			testAdapter("hci1", "00:11:22:33:44:66"),
		},
		Devices: []Device{
			testDevice("hci0", testMAC, "Headphones"),
			testDevice("hci1", testMAC, "Headphones BT"),
			testDevice("hci1", "11:22:33:44:55:66", "Keyboard"),
		},
	}}
}

func waitForPending(t *testing.T, svc *Service, kind string) PairingPrompt {
	t.Helper()
	deadline := time.Now().Add(3 * time.Second)
	for time.Now().Before(deadline) {
		pending, err := svc.PairingPending(context.Background())
		if err == nil {
			for _, p := range pending {
				if p.Kind == kind {
					return p
				}
			}
		}
		time.Sleep(5 * time.Millisecond)
	}
	t.Fatalf("timed out waiting for pairing prompt kind %q", kind)
	return PairingPrompt{}
}

func TestMultiAdapterAmbiguity(t *testing.T) {
	fake := twoAdapterFake()
	svc := NewService(&Options{Backend: fake})
	ctx := context.Background()
	if _, err := svc.DeviceGet(ctx, "", testMAC); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("DeviceGet ambiguous: want ErrInvalidArgument, got %v", err)
	}
	dev, err := svc.DeviceGet(ctx, "hci1", strings.ToLower(testMAC))
	if err != nil {
		t.Fatalf("DeviceGet explicit: %v", err)
	}
	if dev.Adapter != "hci1" || dev.Address != testMAC {
		t.Fatalf("DeviceGet explicit: got %+v", dev)
	}
	if err := svc.AdapterSet(ctx, AdapterSetRequest{Powered: boolPtr(true)}); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("AdapterSet ambiguous: want ErrInvalidArgument, got %v", err)
	} else if !strings.Contains(err.Error(), "hci0") || !strings.Contains(err.Error(), "hci1") {
		t.Fatalf("AdapterSet ambiguous message should list adapters: %v", err)
	}
	if _, err := svc.Devices(ctx, ""); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("Devices ambiguous: want ErrInvalidArgument, got %v", err)
	}
	devs, err := svc.Devices(ctx, "hci0")
	if err != nil || len(devs) != 1 {
		t.Fatalf("Devices hci0: err=%v len=%d", err, len(devs))
	}
}

func TestCompositeAndPathDeviceIDs(t *testing.T) {
	fake := twoAdapterFake()
	svc := NewService(&Options{Backend: fake})
	ctx := context.Background()
	dev, err := svc.DeviceGet(ctx, "", "hci0/"+testMAC)
	if err != nil || dev.Adapter != "hci0" {
		t.Fatalf("composite: err=%v dev=%+v", err, dev)
	}
	dev, err = svc.DeviceGet(ctx, "", "/org/bluez/hci1/dev_AA_BB_CC_DD_EE_FF")
	if err != nil || dev.Adapter != "hci1" {
		t.Fatalf("path: err=%v dev=%+v", err, dev)
	}
}

func TestDeviceNotFound(t *testing.T) {
	svc := NewService(&Options{Backend: singleAdapterFake()})
	ctx := context.Background()
	if _, err := svc.DeviceGet(ctx, "hci0", "00:00:00:00:00:01"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("want ErrNotFound, got %v", err)
	}
	if err := svc.AdapterSet(ctx, AdapterSetRequest{Adapter: "hci9", Powered: boolPtr(true)}); !errors.Is(err, ErrNotFound) {
		t.Fatalf("adapter want ErrNotFound, got %v", err)
	}
}

func TestDisabledService(t *testing.T) {
	fake := singleAdapterFake()
	svc := NewService(&Options{Disabled: true, Backend: fake})
	ctx := context.Background()
	st, err := svc.Status(ctx)
	if err != nil || st.State != "disabled" || !st.Disabled {
		t.Fatalf("Status: err=%v st=%+v", err, st)
	}
	caps, err := svc.Capabilities(ctx)
	if err != nil || caps.Discovery || caps.PairingAgent || caps.Connect {
		t.Fatalf("Capabilities: err=%v caps=%+v", err, caps)
	}
	if _, err := svc.Adapters(ctx); !errors.Is(err, ErrUnavailable) {
		t.Fatalf("Adapters: want ErrUnavailable, got %v", err)
	}
	if _, err := svc.PairingPending(ctx); !errors.Is(err, ErrUnavailable) {
		t.Fatalf("PairingPending: want ErrUnavailable, got %v", err)
	}
	if err := svc.Pair(ctx, "hci0", testMAC); !errors.Is(err, ErrUnavailable) {
		t.Fatalf("Pair: want ErrUnavailable, got %v", err)
	}
	fake.mu.Lock()
	calls := fake.snapCalls
	fake.mu.Unlock()
	if calls != 0 {
		t.Fatalf("disabled service called backend Snapshot %d times", calls)
	}
}

func TestUnavailableSnapshot(t *testing.T) {
	fake := &fakeBackend{snapErr: fmt.Errorf("%w: org.bluez not owned; bluetoothd is not running", ErrUnavailable)}
	svc := NewService(&Options{Backend: fake})
	ctx := context.Background()
	st, err := svc.Status(ctx)
	if err != nil {
		t.Fatalf("Status err: %v", err)
	}
	if st.State != "unavailable" || !strings.Contains(st.Detail, "not owned") {
		t.Fatalf("Status: %+v", st)
	}
	if _, err := svc.Devices(ctx, ""); !errors.Is(err, ErrUnavailable) {
		t.Fatalf("Devices: want ErrUnavailable, got %v", err)
	}
	caps, err := svc.Capabilities(ctx)
	if err != nil {
		t.Fatalf("Capabilities err: %v", err)
	}
	if caps.Discovery || caps.Connect || len(caps.Backends) != 1 || caps.Backends[0].Available {
		t.Fatalf("Capabilities: %+v", caps)
	}
}

func TestAdapterAndDeviceSetValidation(t *testing.T) {
	svc := NewService(&Options{Backend: singleAdapterFake()})
	ctx := context.Background()
	if err := svc.AdapterSet(ctx, AdapterSetRequest{Adapter: "hci0"}); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("AdapterSet no fields: %v", err)
	}
	if err := svc.DeviceSet(ctx, DeviceSetRequest{Adapter: "hci0", Device: testMAC}); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("DeviceSet no fields: %v", err)
	}
	if err := svc.ConnectProfile(ctx, "hci0", testMAC, ""); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("ConnectProfile empty uuid: %v", err)
	}
	if err := svc.DeviceSet(ctx, DeviceSetRequest{Adapter: "hci0", Device: testMAC, Trusted: boolPtr(true)}); err != nil {
		t.Fatalf("DeviceSet ok: %v", err)
	}
}

func TestDiscoveryTrackingAndScan(t *testing.T) {
	fake := twoAdapterFake()
	svc := NewService(&Options{Backend: fake})
	ctx := context.Background()
	if err := svc.DiscoveryStart(ctx, "hci0", nil); err != nil {
		t.Fatalf("DiscoveryStart: %v", err)
	}
	if err := svc.DiscoveryStart(ctx, "hci0", nil); !errors.Is(err, ErrInProgress) {
		t.Fatalf("second DiscoveryStart: want ErrInProgress, got %v", err)
	}
	if err := svc.DiscoveryStop(ctx, "hci1"); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("untracked DiscoveryStop: want ErrInvalidArgument, got %v", err)
	}
	if _, err := svc.Scan(ctx, "hci0", 10*time.Millisecond, nil); !errors.Is(err, ErrInProgress) {
		t.Fatalf("Scan while busy: want ErrInProgress, got %v", err)
	}
	if err := svc.DiscoveryStop(ctx, "hci0"); err != nil {
		t.Fatalf("DiscoveryStop: %v", err)
	}
	fake.mu.Lock()
	starts, stops := fake.startDiscCalls, fake.stopDiscCalls
	fake.mu.Unlock()
	if starts != 1 || stops != 1 {
		t.Fatalf("calls starts=%d stops=%d want 1/1", starts, stops)
	}
	devs, err := svc.Scan(ctx, "hci0", 20*time.Millisecond, nil)
	if err != nil {
		t.Fatalf("Scan: %v", err)
	}
	if len(devs) != 1 || devs[0].Adapter != "hci0" {
		t.Fatalf("Scan devices: %+v", devs)
	}
	fake.mu.Lock()
	starts, stops = fake.startDiscCalls, fake.stopDiscCalls
	fake.mu.Unlock()
	if starts != 2 || stops != 2 {
		t.Fatalf("after Scan calls starts=%d stops=%d want 2/2", starts, stops)
	}
}

func TestPairingPinFlow(t *testing.T) {
	fake := singleAdapterFake()
	var gotPin string
	fake.pairHook = func(handler AgentHandler, devicePath string) error {
		pin, err := handler.RequestPinCode(devicePath)
		gotPin = pin
		return err
	}
	svc := NewService(&Options{Backend: fake})
	errCh := make(chan error, 1)
	go func() { errCh <- svc.Pair(context.Background(), "hci0", testMAC) }()
	prompt := waitForPending(t, svc, "pin-code-request")
	if prompt.Device != testMAC || prompt.Adapter != "hci0" || prompt.Name != "Headphones" {
		t.Fatalf("prompt: %+v", prompt)
	}
	if err := svc.PairingReply(context.Background(), ReplyRequest{ID: prompt.ID, Pincode: "12!4"}); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("bad pin: want ErrInvalidArgument, got %v", err)
	}
	if err := svc.PairingReply(context.Background(), ReplyRequest{ID: prompt.ID, Pincode: "1234"}); err != nil {
		t.Fatalf("good pin reply: %v", err)
	}
	if err := <-errCh; err != nil {
		t.Fatalf("Pair: %v", err)
	}
	if gotPin != "1234" {
		t.Fatalf("gotPin=%q want 1234", gotPin)
	}
	if !fake.agentStarted {
		t.Fatal("agent was not started by Pair")
	}
}

func TestPairingPasskeyFlow(t *testing.T) {
	fake := singleAdapterFake()
	var gotPasskey uint32
	fake.pairHook = func(handler AgentHandler, devicePath string) error {
		pk, err := handler.RequestPasskey(devicePath)
		gotPasskey = pk
		return err
	}
	svc := NewService(&Options{Backend: fake})
	errCh := make(chan error, 1)
	go func() { errCh <- svc.Pair(context.Background(), "hci0", testMAC) }()
	prompt := waitForPending(t, svc, "passkey-request")
	if err := svc.PairingReply(context.Background(), ReplyRequest{ID: prompt.ID, Passkey: u32Ptr(1000000)}); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("oversized passkey: want ErrInvalidArgument, got %v", err)
	}
	if err := svc.PairingReply(context.Background(), ReplyRequest{ID: prompt.ID, Passkey: u32Ptr(123456)}); err != nil {
		t.Fatalf("passkey reply: %v", err)
	}
	if err := <-errCh; err != nil {
		t.Fatalf("Pair: %v", err)
	}
	if gotPasskey != 123456 {
		t.Fatalf("gotPasskey=%d want 123456", gotPasskey)
	}
}

func TestPairingConfirmReject(t *testing.T) {
	fake := singleAdapterFake()
	fake.pairHook = func(handler AgentHandler, devicePath string) error {
		return handler.RequestConfirmation(devicePath, 654321)
	}
	svc := NewService(&Options{Backend: fake})
	errCh := make(chan error, 1)
	go func() { errCh <- svc.Pair(context.Background(), "hci0", testMAC) }()
	prompt := waitForPending(t, svc, "confirm-passkey")
	if prompt.Passkey == nil || *prompt.Passkey != 654321 {
		t.Fatalf("prompt passkey: %+v", prompt)
	}
	if err := svc.PairingReply(context.Background(), ReplyRequest{ID: prompt.ID, Pincode: "1234"}); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("wrong field: want ErrInvalidArgument, got %v", err)
	}
	if err := svc.PairingReply(context.Background(), ReplyRequest{ID: prompt.ID, Accept: boolPtr(false)}); err != nil {
		t.Fatalf("reject reply: %v", err)
	}
	if err := <-errCh; !errors.Is(err, ErrPermission) {
		t.Fatalf("Pair: want ErrPermission, got %v", err)
	}
}

func TestPairingReplyUnknownAndCancel(t *testing.T) {
	fake := singleAdapterFake()
	fake.pairHook = func(handler AgentHandler, devicePath string) error {
		_, err := handler.RequestPinCode(devicePath)
		return err
	}
	svc := NewService(&Options{Backend: fake})
	ctx := context.Background()
	if err := svc.PairingReply(ctx, ReplyRequest{ID: "pairing-999", Pincode: "1"}); !errors.Is(err, ErrNotFound) {
		t.Fatalf("unknown reply: want ErrNotFound, got %v", err)
	}
	if err := svc.PairingCancel(ctx, "pairing-999"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("unknown cancel: want ErrNotFound, got %v", err)
	}
	errCh := make(chan error, 1)
	go func() { errCh <- svc.Pair(ctx, "hci0", testMAC) }()
	prompt := waitForPending(t, svc, "pin-code-request")
	if err := svc.PairingCancel(ctx, prompt.ID); err != nil {
		t.Fatalf("cancel: %v", err)
	}
	if err := <-errCh; !errors.Is(err, ErrCanceled) {
		t.Fatalf("Pair after cancel: want ErrCanceled, got %v", err)
	}
}

func TestSetAgentCapability(t *testing.T) {
	fake := singleAdapterFake()
	svc := NewService(&Options{Backend: fake})
	ctx := context.Background()
	if err := svc.SetAgentCapability(ctx, "bogus"); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("bogus capability: %v", err)
	}
	if err := svc.SetAgentCapability(ctx, "DisplayOnly"); err != nil {
		t.Fatalf("set capability: %v", err)
	}
	st, err := svc.Status(ctx)
	if err != nil || st.AgentCapability != "DisplayOnly" {
		t.Fatalf("Status capability: err=%v st=%+v", err, st)
	}
}
