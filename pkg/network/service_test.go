package network

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"
)

type fakeObserver struct {
	devices []Device
	routes  []Route
	aps     []AccessPoint
}

func (f *fakeObserver) Name() string { return BackendNetlink }
func (f *fakeObserver) Snapshot(ctx context.Context) ([]Device, []Route, error) {
	return f.devices, f.routes, nil
}
func (f *fakeObserver) CachedAccessPoints(ctx context.Context, device string) ([]AccessPoint, error) {
	return f.aps, nil
}
func (f *fakeObserver) ScanAccessPoints(ctx context.Context, device string) error { return nil }
func (f *fakeObserver) Watch(ctx context.Context, emit func(Event)) error         { return ctx.Err() }

type fakeBackend struct {
	name         string
	devices      []Device
	connectCalls int
	disconnects  int
	lastReq      ConnectRequest
}

func (f *fakeBackend) Name() string { return f.name }
func (f *fakeBackend) Probe(ctx context.Context) error {
	return nil
}
func (f *fakeBackend) ListDevices(ctx context.Context) ([]Device, error) {
	return f.devices, nil
}
func (f *fakeBackend) AccessPoints(ctx context.Context, d Device, scan bool) ([]AccessPoint, error) {
	return []AccessPoint{{Device: d.Name, SSID: "Home", Signal: 80}}, nil
}
func (f *fakeBackend) ConnectWifi(ctx context.Context, d Device, req ConnectRequest) error {
	f.connectCalls++
	f.lastReq = req
	return nil
}
func (f *fakeBackend) DisconnectDevice(ctx context.Context, d Device) error {
	f.disconnects++
	return nil
}
func (f *fakeBackend) ForgetWifi(ctx context.Context, d Device, ssid string) error { return nil }
func (f *fakeBackend) Profiles(ctx context.Context) ([]ConnectionProfile, error) {
	return []ConnectionProfile{{ID: "p1", Name: "Home", Backend: f.name}}, nil
}
func (f *fakeBackend) ActivateProfile(ctx context.Context, p ConnectionProfile) error { return nil }
func (f *fakeBackend) DeactivateProfile(ctx context.Context, p ConnectionProfile) error {
	return nil
}

func boolp(b bool) *bool { return &b }

func TestServiceSingleWriterPriority(t *testing.T) {
	obs := &fakeObserver{devices: []Device{{ID: "wlan0", Name: "wlan0", Kind: KindWiFi, MAC: "aa:bb"}}}
	nm := &fakeBackend{name: BackendNetworkManager, devices: []Device{{Name: "wlan0", Kind: KindWiFi, Backend: BackendNetworkManager, BackendRef: "/nm/wlan0", Managed: true, SSID: "Home", Connected: true}}}
	iwd := &fakeBackend{name: BackendIWD, devices: []Device{{Name: "wlan0", Kind: KindWiFi, Backend: BackendIWD, BackendRef: "/iwd/wlan0", Managed: true, SSID: "Other", Connected: true}}}
	svc := NewService(&Options{Observer: obs, Backends: []any{nm, iwd}})
	devs, err := svc.Devices(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if len(devs) != 1 || devs[0].Backend != BackendNetworkManager || devs[0].SSID != "Home" {
		t.Fatalf("merged = %+v", devs)
	}
	if err := svc.ConnectWifi(context.Background(), ConnectRequest{Device: "wlan0", SSID: "Home"}); err != nil {
		t.Fatal(err)
	}
	if nm.connectCalls != 1 || iwd.connectCalls != 0 {
		t.Fatalf("nm calls=%d iwd calls=%d, want only NM to write", nm.connectCalls, iwd.connectCalls)
	}
}

type fakeLister struct {
	name    string
	devices []Device
}

func (f *fakeLister) Name() string                    { return f.name }
func (f *fakeLister) Probe(ctx context.Context) error { return nil }
func (f *fakeLister) ListDevices(ctx context.Context) ([]Device, error) {
	return f.devices, nil
}

func TestServiceUnsupportedWhenNetworkdOwnsWifi(t *testing.T) {
	obs := &fakeObserver{devices: []Device{{ID: "wlan0", Name: "wlan0", Kind: KindWiFi}}}
	nd := &fakeLister{name: BackendSystemdNetworkd, devices: []Device{{Name: "wlan0", Kind: KindWiFi, Backend: BackendSystemdNetworkd, Managed: true}}}
	svc := NewService(&Options{Observer: obs, Backends: []any{nd}})
	err := svc.ConnectWifi(context.Background(), ConnectRequest{Device: "wlan0", SSID: "Home"})
	if !errors.Is(err, ErrUnsupported) {
		t.Fatalf("err = %v, want ErrUnsupported", err)
	}
}

type fakeRadioBackend struct {
	radios []Radio
	calls  []Radio
	powers []bool
}

func (f *fakeRadioBackend) Name() string { return BackendNetworkManager }
func (f *fakeRadioBackend) Radios(ctx context.Context) ([]Radio, error) {
	return f.radios, nil
}
func (f *fakeRadioBackend) SetRadioPower(ctx context.Context, r Radio, powered bool) error {
	f.calls = append(f.calls, r)
	f.powers = append(f.powers, powered)
	return nil
}

func TestSetRadioPowerMatchesManagerLevelRadio(t *testing.T) {
	fake := &fakeRadioBackend{radios: []Radio{{Kind: "wifi", Name: "wifi", Powered: false, Backend: BackendNetworkManager}}}
	svc := NewService(&Options{Observer: &fakeObserver{}, Backends: []any{fake}})
	if err := svc.SetRadioPower(context.Background(), "wifi", "wlan0", true); err != nil {
		t.Fatal(err)
	}
	if len(fake.calls) != 1 || !fake.powers[0] {
		t.Fatalf("calls=%+v powers=%v", fake.calls, fake.powers)
	}
}

func TestServiceDisabled(t *testing.T) {
	svc := NewService(&Options{Disabled: true})
	st, err := svc.Status(context.Background())
	if err != nil || st.State != "disabled" {
		t.Fatalf("status=%+v err=%v", st, err)
	}
	if _, err := svc.Devices(context.Background()); !errors.Is(err, ErrUnavailable) {
		t.Fatalf("devices err=%v", err)
	}
}

func TestRfkillSysfsListAndWrite(t *testing.T) {
	root := t.TempDir()
	dir := filepath.Join(root, "rfkill0")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	for name, content := range map[string]string{"type": "1", "name": "phy0", "soft": "0", "hard": "0"} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	devPath := filepath.Join(t.TempDir(), "rfkill")
	if err := os.WriteFile(devPath, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	b := &rfkillBackend{sysfsRoot: root, devPath: devPath}
	radios, err := b.Radios(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if len(radios) != 1 || radios[0].Kind != "wifi" || !radios[0].Powered {
		t.Fatalf("radios=%+v", radios)
	}
	if err := b.SetRadioPower(context.Background(), radios[0], false); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(devPath)
	if err != nil {
		t.Fatal(err)
	}
	if len(data) != 8 || data[4] != 1 || data[5] != 2 || data[6] != 1 {
		t.Fatalf("rfkill event bytes = %v", data)
	}
}
