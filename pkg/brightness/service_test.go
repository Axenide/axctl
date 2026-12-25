package brightness

import (
	"fmt"
	"sync"
	"testing"
	"time"
)

type fakeClock struct {
	mu sync.Mutex
	t  time.Time
}

func (c *fakeClock) Now() time.Time {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.t
}

func (c *fakeClock) Advance(d time.Duration) {
	c.mu.Lock()
	c.t = c.t.Add(d)
	c.mu.Unlock()
}

type recordedApply struct {
	device string
	value  float64
}

type fakeBackend struct {
	kindStr  string
	devs     []Device
	values   map[string]float64
	enumErr  error
	readErr  error
	applyErr error
	delay    time.Duration

	mu        sync.Mutex
	enumCalls int
	readCalls int
	applies   []recordedApply
}

func newFakeBackend(kind string, devs []Device) *fakeBackend {
	values := map[string]float64{}
	return &fakeBackend{kindStr: kind, devs: devs, values: values}
}

func (f *fakeBackend) kind() string { return f.kindStr }

func (f *fakeBackend) enumerate() ([]Device, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.enumCalls++
	if f.enumErr != nil {
		return nil, f.enumErr
	}
	return cloneDevices(f.devs), nil
}

func (f *fakeBackend) read(d Device) (float64, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.readCalls++
	if f.readErr != nil {
		return 0, f.readErr
	}
	v, ok := f.values[d.Name]
	if !ok {
		return 0, fmt.Errorf("no value for %q", d.Name)
	}
	return v, nil
}

func (f *fakeBackend) apply(d Device, value float64) error {
	if f.delay > 0 {
		time.Sleep(f.delay)
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.applyErr != nil {
		f.applies = append(f.applies, recordedApply{d.Name, value})
		return f.applyErr
	}
	f.values[d.Name] = value
	f.applies = append(f.applies, recordedApply{d.Name, value})
	return nil
}

func (f *fakeBackend) applyCount() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.applies)
}

func (f *fakeBackend) hardwareValue(name string) float64 {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.values[name]
}

func newFakeService(clock *fakeClock, backlightDevs, ddcDevs []Device) (*Service, *fakeBackend, *fakeBackend) {
	bl := newFakeBackend(KindBacklight, backlightDevs)
	dd := newFakeBackend(KindDDC, ddcDevs)
	opts := &Options{
		BacklightRoot:     tTempDir(),
		I2CDevDir:         tTempDir(),
		BacklightCoalesce: 40 * time.Millisecond,
		DDCCoalesce:       40 * time.Millisecond,
	}
	if clock != nil {
		opts.Now = clock.Now
	}
	svc := NewService(opts)
	svc.backlight = bl
	svc.ddc = dd
	return svc, bl, dd
}

var tempDirCounter int

func tTempDir() string {
	tempDirCounter++
	return fmt.Sprintf("/tmp/axctl-brightness-test-%d", tempDirCounter)
}

func TestCoalescingRapidSets(t *testing.T) {
	dev := Device{Name: "backlight-intel_backlight", Key: "backlight", Kind: KindBacklight}
	svc, bl, _ := newFakeService(nil, []Device{dev}, nil)
	bl.values[dev.Name] = 0.1

	var events []float64
	var eventsMu sync.Mutex
	svc.SetOnChange(func(_ string, v float64) {
		eventsMu.Lock()
		events = append(events, v)
		eventsMu.Unlock()
	})

	if err := svc.Set(dev.Name, 0.2); err != nil {
		t.Fatalf("first set: %v", err)
	}
	if got := bl.hardwareValue(dev.Name); got != 0.2 {
		t.Fatalf("idle set must apply synchronously, hardware = %v", got)
	}

	last := 0.2
	for i := 1; i <= 30; i++ {
		last = 0.2 + float64(i)*0.01
		if err := svc.Set(dev.Name, last); err != nil {
			t.Fatalf("rapid set %d: %v", i, err)
		}
	}

	// Logical value is already the latest submitted value even though
	// the hardware write is still coalesced.
	got, err := svc.Get(dev.Name)
	if err != nil {
		t.Fatalf("get during coalescing: %v", err)
	}
	if got != last {
		t.Errorf("logical get = %v, want latest submitted %v", got, last)
	}

	if err := svc.Flush(dev.Name); err != nil {
		t.Fatalf("flush: %v", err)
	}
	if got := bl.hardwareValue(dev.Name); got != last {
		t.Errorf("hardware after flush = %v, want %v", got, last)
	}
	if n := bl.applyCount(); n > 4 {
		t.Errorf("hardware applies = %d, want at most 4 for 31 rapid sets", n)
	}
	eventsMu.Lock()
	if len(events) == 0 {
		t.Errorf("expected change events after applies")
	}
	eventsMu.Unlock()
	svc.Close()
}

func TestAdjustAccumulatesLogicallyAndClamps(t *testing.T) {
	dev := Device{Name: "ddc-3", Key: "ddc-3", Kind: KindDDC, Bus: "3"}
	svc, _, dd := newFakeService(nil, nil, []Device{dev})
	dd.values[dev.Name] = 0.5

	if err := svc.Set(dev.Name, 0.5); err != nil {
		t.Fatalf("seed set: %v", err)
	}
	for i := 0; i < 3; i++ {
		if err := svc.Adjust(dev.Name, 0.1); err != nil {
			t.Fatalf("adjust %d: %v", i, err)
		}
	}
	got, err := svc.Get(dev.Name)
	if err != nil {
		t.Fatalf("get: %v", err)
	}
	if got < 0.79 || got > 0.81 {
		t.Errorf("logical adjust x3 = %v, want ~0.8", got)
	}
	if err := svc.Adjust(dev.Name, -10); err != nil {
		t.Fatalf("adjust clamp low: %v", err)
	}
	got, _ = svc.Get(dev.Name)
	if got != 0.05 {
		t.Errorf("clamped low = %v, want 0.05", got)
	}
	if err := svc.Adjust(dev.Name, 10); err != nil {
		t.Fatalf("adjust clamp high: %v", err)
	}
	got, _ = svc.Get(dev.Name)
	if got != 1 {
		t.Errorf("clamped high = %v, want 1", got)
	}
	if err := svc.Flush(dev.Name); err != nil {
		t.Fatalf("flush: %v", err)
	}
	if got := dd.hardwareValue(dev.Name); got != 1 {
		t.Errorf("hardware = %v, want 1", got)
	}
	svc.Close()
}

func TestFlushSurfacesCoalescedErrorAndGetRereadsHardware(t *testing.T) {
	dev := Device{Name: "backlight-intel_backlight", Key: "backlight", Kind: KindBacklight}
	svc, bl, _ := newFakeService(nil, []Device{dev}, nil)
	bl.values[dev.Name] = 0.3

	if err := svc.Set(dev.Name, 0.4); err != nil {
		t.Fatalf("seed set: %v", err)
	}
	bl.applyErr = fmt.Errorf("permission denied")
	if err := svc.Set(dev.Name, 0.9); err != nil {
		t.Fatalf("coalesced set should be accepted: %v", err)
	}
	if err := svc.Flush(dev.Name); err == nil {
		t.Fatalf("flush must surface the hardware error")
	}
	got, err := svc.Get(dev.Name)
	if err != nil {
		t.Fatalf("get after failed flush: %v", err)
	}
	if got != 0.4 {
		t.Errorf("get after failed apply = %v, want hardware truth 0.4 (last successful apply)", got)
	}
	svc.Close()
}

func TestSynchronousSetErrorIsReturned(t *testing.T) {
	dev := Device{Name: "backlight-intel_backlight", Key: "backlight", Kind: KindBacklight}
	svc, bl, _ := newFakeService(nil, []Device{dev}, nil)
	bl.values[dev.Name] = 0.3
	bl.applyErr = fmt.Errorf("permission denied")
	if err := svc.Set(dev.Name, 0.6); err == nil {
		t.Fatalf("expected synchronous apply error")
	}
	svc.Close()
}

func TestEnumerationCacheTTL(t *testing.T) {
	clock := &fakeClock{t: time.Unix(1_700_000_000, 0)}
	dev := Device{Name: "ddc-3", Key: "ddc-3", Kind: KindDDC, Bus: "3"}
	svc, _, dd := newFakeService(clock, nil, []Device{dev})
	dd.values[dev.Name] = 0.5
	svc.enumerationTTL = time.Minute

	if _, err := svc.List(); err != nil {
		t.Fatalf("list 1: %v", err)
	}
	if _, err := svc.List(); err != nil {
		t.Fatalf("list 2: %v", err)
	}
	dd.mu.Lock()
	calls := dd.enumCalls
	dd.mu.Unlock()
	if calls != 1 {
		t.Errorf("enumerate calls = %d, want 1 (cached)", calls)
	}

	// List returns the stale cache immediately and refreshes in the
	// background; wait for the refresh to land.
	clock.Advance(2 * time.Minute)
	if _, err := svc.List(); err != nil {
		t.Fatalf("list 3: %v", err)
	}
	deadline := time.Now().Add(2 * time.Second)
	for {
		dd.mu.Lock()
		calls = dd.enumCalls
		dd.mu.Unlock()
		if calls >= 2 || time.Now().After(deadline) {
			break
		}
		time.Sleep(5 * time.Millisecond)
	}
	if calls != 2 {
		t.Errorf("enumerate calls after TTL refresh = %d, want 2", calls)
	}
	svc.Close()
}

func TestDDCReadCacheTTL(t *testing.T) {
	clock := &fakeClock{t: time.Unix(1_700_000_000, 0)}
	dev := Device{Name: "ddc-3", Key: "ddc-3", Kind: KindDDC, Bus: "3"}
	svc, _, dd := newFakeService(clock, nil, []Device{dev})
	dd.values[dev.Name] = 0.5
	svc.ddcCacheTTL = time.Minute

	for i := 0; i < 3; i++ {
		if _, err := svc.Get(dev.Name); err != nil {
			t.Fatalf("get %d: %v", i, err)
		}
	}
	dd.mu.Lock()
	calls := dd.readCalls
	dd.mu.Unlock()
	if calls != 1 {
		t.Errorf("hardware reads = %d, want 1 within cache TTL", calls)
	}

	dd.values[dev.Name] = 0.7
	clock.Advance(2 * time.Minute)
	v, err := svc.Get(dev.Name)
	if err != nil {
		t.Fatalf("get after TTL: %v", err)
	}
	if v != 0.7 {
		t.Errorf("get after TTL = %v, want fresh hardware 0.7", v)
	}
	svc.Close()
}

func TestResolveSelectors(t *testing.T) {
	blDev := Device{Name: "backlight-intel_backlight", Key: "backlight", Kind: KindBacklight}
	ddDev := Device{Name: "ddc-3", Key: "ddc-3", Kind: KindDDC, Bus: "3"}
	svc, _, _ := newFakeService(nil, []Device{blDev}, []Device{ddDev})

	all, err := svc.ResolveTargets("")
	if err != nil || len(all) != 2 {
		t.Errorf("all = %v, %v", all, err)
	}
	group, err := svc.ResolveTargets("backlight")
	if err != nil || len(group) != 1 || group[0].Name != blDev.Name {
		t.Errorf("backlight group = %v, %v", group, err)
	}
	if _, err := svc.ResolveTargets("nope"); err == nil {
		t.Errorf("expected unknown monitor error")
	}
	allDevs, err := svc.ListFiltered("ddc-3")
	if err != nil || len(allDevs) != 1 {
		t.Errorf("filtered list = %v, %v", allDevs, err)
	}
	svc.Close()
}

func TestCloseFlushesPending(t *testing.T) {
	dev := Device{Name: "backlight-intel_backlight", Key: "backlight", Kind: KindBacklight}
	svc, bl, _ := newFakeService(nil, []Device{dev}, nil)
	bl.values[dev.Name] = 0.1
	if err := svc.Set(dev.Name, 0.2); err != nil {
		t.Fatalf("seed: %v", err)
	}
	if err := svc.Set(dev.Name, 0.85); err != nil {
		t.Fatalf("queued set: %v", err)
	}
	svc.Close()
	if got := bl.hardwareValue(dev.Name); got != 0.85 {
		t.Errorf("hardware after Close = %v, want flushed 0.85", got)
	}
}

func TestResolveKnownDeviceSkipsReenumeration(t *testing.T) {
	clock := &fakeClock{t: time.Unix(1_700_000_000, 0)}
	dev := Device{Name: "ddc-3", Key: "ddc-3", Kind: KindDDC, Bus: "3"}
	svc, _, dd := newFakeService(clock, nil, []Device{dev})
	dd.values[dev.Name] = 0.5
	svc.enumerationTTL = time.Minute
	svc.ddcCacheTTL = time.Hour

	if _, err := svc.List(); err != nil {
		t.Fatalf("initial list: %v", err)
	}

	// Enumeration TTL expired: targeting a known device must resolve
	// from cache without paying a hardware re-probe.
	clock.Advance(2 * time.Minute)
	if err := svc.Set(dev.Name, 0.6); err != nil {
		t.Fatalf("set known device: %v", err)
	}
	if _, err := svc.Get(dev.Name); err != nil {
		t.Fatalf("get known device: %v", err)
	}
	dd.mu.Lock()
	calls := dd.enumCalls
	dd.mu.Unlock()
	if calls != 1 {
		t.Errorf("enumerate calls = %d, want 1 (known-device resolve must reuse cache)", calls)
	}

	// List still drives the TTL refresh, in the background.
	if _, err := svc.List(); err != nil {
		t.Fatalf("list after TTL: %v", err)
	}
	deadline := time.Now().Add(2 * time.Second)
	for {
		dd.mu.Lock()
		calls = dd.enumCalls
		dd.mu.Unlock()
		if calls >= 2 || time.Now().After(deadline) {
			break
		}
		time.Sleep(5 * time.Millisecond)
	}
	if calls != 2 {
		t.Errorf("enumerate calls after List refresh = %d, want 2", calls)
	}
	svc.Close()
}
