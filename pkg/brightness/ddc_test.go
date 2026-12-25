package brightness

import (
	"bytes"
	"fmt"
	"os"
	"path/filepath"
	"sync"
	"testing"
	"time"
)

type fakeI2C struct {
	slave              int
	writes             [][]byte
	reads              map[int][][]byte
	writeErrsRemaining int
	readErrsRemaining  int
}

func newFakeI2C() *fakeI2C {
	return &fakeI2C{reads: map[int][][]byte{}}
}

func (f *fakeI2C) SetSlave(addr int) error { f.slave = addr; return nil }

func (f *fakeI2C) Write(data []byte) error {
	if f.writeErrsRemaining > 0 {
		f.writeErrsRemaining--
		return fmt.Errorf("bus busy")
	}
	f.writes = append(f.writes, append([]byte(nil), data...))
	return nil
}

func (f *fakeI2C) Read(data []byte) error {
	if f.readErrsRemaining > 0 {
		f.readErrsRemaining--
		return fmt.Errorf("timeout")
	}
	q := f.reads[f.slave]
	if len(q) == 0 {
		return fmt.Errorf("no scripted reply for slave 0x%02x", f.slave)
	}
	chunk := q[0]
	f.reads[f.slave] = q[1:]
	if len(chunk) > len(data) {
		f.reads[f.slave] = append([][]byte{chunk[len(data):]}, f.reads[f.slave]...)
		chunk = chunk[:len(data)]
	}
	copy(data, chunk)
	return nil
}

func (f *fakeI2C) Close() error { return nil }

func ddcReplyBytes(resultCode, vcp byte, max, current uint16) []byte {
	b := []byte{0x6e, 0x88, 0x02, resultCode, vcp, 0x01, byte(max >> 8), byte(max), byte(current >> 8), byte(current)}
	var sum byte
	for _, x := range b {
		sum ^= x
	}
	return append(b, sum^0x50)
}

func fastDDCClient(dir string) *ddcClient {
	c := newDDCClient(dir)
	c.sleep = func(time.Duration) {}
	c.waitGet = 0
	c.waitSet = 0
	return c
}

func TestBuildFrames(t *testing.T) {
	got := buildGetVCPFrame(0x10)
	want := []byte{0x51, 0x82, 0x01, 0x10, 0xac}
	if !bytes.Equal(got, want) {
		t.Errorf("get frame = % x, want % x", got, want)
	}
	got = buildSetVCPFrame(0x10, 50)
	want = []byte{0x51, 0x84, 0x03, 0x10, 0x00, 0x32, 0x9a}
	if !bytes.Equal(got, want) {
		t.Errorf("set frame = % x, want % x", got, want)
	}
}

func TestParseVCPReply(t *testing.T) {
	r, err := parseVCPReply(ddcReplyBytes(0, 0x10, 200, 50))
	if err != nil {
		t.Fatalf("parse: %v", err)
	}
	if r.max != 200 || r.current != 50 || r.vcp != 0x10 {
		t.Errorf("reply = %+v", r)
	}

	bad := ddcReplyBytes(0, 0x10, 100, 10)
	bad[len(bad)-1] ^= 0xff
	if _, err := parseVCPReply(bad); err == nil {
		t.Errorf("expected checksum error")
	}
	if _, err := parseVCPReply([]byte{0x01, 0x02}); err == nil {
		t.Errorf("expected short reply error")
	}
}

func TestGetVCPSkipsGarbageReply(t *testing.T) {
	c := fastDDCClient(t.TempDir())
	fake := newFakeI2C()
	bad := ddcReplyBytes(0, 0x10, 100, 10)
	bad[len(bad)-1] ^= 0xff
	fake.reads[i2cSlaveAddressDDC] = [][]byte{bad, ddcReplyBytes(0, 0x10, 100, 60)}
	reply, err := c.getVCP(fake, "3", 0x10, 1)
	if err != nil {
		t.Fatalf("getVCP: %v", err)
	}
	if reply.current != 60 {
		t.Errorf("current = %d, want 60", reply.current)
	}
}

func TestGetVCPRetriesTransientErrors(t *testing.T) {
	c := fastDDCClient(t.TempDir())
	fake := newFakeI2C()
	fake.writeErrsRemaining = 2
	fake.reads[i2cSlaveAddressDDC] = [][]byte{ddcReplyBytes(0, 0x10, 100, 25)}
	reply, err := c.getVCP(fake, "3", 0x10, 3)
	if err != nil {
		t.Fatalf("getVCP: %v", err)
	}
	if reply.current != 25 {
		t.Errorf("current = %d, want 25", reply.current)
	}
	if len(fake.writes) != 1 {
		t.Errorf("successful writes = %d, want 1 (2 failed before)", len(fake.writes))
	}
}

func TestGetVCPUnsupportedFeature(t *testing.T) {
	c := fastDDCClient(t.TempDir())
	fake := newFakeI2C()
	fake.reads[i2cSlaveAddressDDC] = [][]byte{ddcReplyBytes(1, 0x10, 100, 0)}
	if _, err := c.getVCP(fake, "3", 0x10, 1); err == nil {
		t.Errorf("expected unsupported feature error")
	}
}

func makeEDIDBlock(manufacturer uint16, product uint16) []byte {
	b := make([]byte, 128)
	copy(b, []byte{0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00})
	b[8] = byte(manufacturer >> 8)
	b[9] = byte(manufacturer)
	b[10] = byte(product)
	b[11] = byte(product >> 8)
	var sum byte
	for _, x := range b[:127] {
		sum += x
	}
	b[127] = -sum
	return b
}

func TestEDIDModel(t *testing.T) {
	edid := makeEDIDBlock(0x1E6D, 0x23EA)
	if !validEDIDBlock(edid) {
		t.Fatal("crafted EDID should validate")
	}
	if got := edidModel(edid); got != "GSM:23EA" {
		t.Errorf("model = %q, want GSM:23EA", got)
	}
	edid[20] ^= 0xff
	if validEDIDBlock(edid) {
		t.Errorf("corrupted EDID should not validate")
	}
}

func stubOpenI2C(t *testing.T, buses map[string]*fakeI2C) {
	t.Helper()
	orig := openI2CBus
	openI2CBus = func(path string) (i2cTransport, error) {
		fake, ok := buses[filepath.Base(path)]
		if !ok {
			return nil, fmt.Errorf("no fake bus for %s", path)
		}
		return fake, nil
	}
	t.Cleanup(func() { openI2CBus = orig })
}

func TestProbeBusAndEnumerate(t *testing.T) {
	dir := t.TempDir()
	for _, name := range []string{"i2c-3", "i2c-9"} {
		if err := os.WriteFile(filepath.Join(dir, name), nil, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	display := newFakeI2C()
	display.reads[i2cSlaveAddressEDID] = [][]byte{makeEDIDBlock(0x1E6D, 0x23EA)}
	display.reads[i2cSlaveAddressDDC] = [][]byte{ddcReplyBytes(0, 0x10, 100, 60)}
	dead := newFakeI2C()
	stubOpenI2C(t, map[string]*fakeI2C{"i2c-3": display, "i2c-9": dead})

	c := fastDDCClient(dir)
	devs, err := c.enumerate()
	if err != nil {
		t.Fatalf("enumerate: %v", err)
	}
	if len(devs) != 1 {
		t.Fatalf("expected 1 display, got %d (%v)", len(devs), devs)
	}
	d := devs[0]
	if d.Name != "ddc-3" || d.Kind != KindDDC || d.Model != "GSM:23EA" {
		t.Errorf("device = %+v", d)
	}
	if d.Brightness == nil || *d.Brightness != 0.6 {
		t.Errorf("brightness = %v, want 0.6", d.Brightness)
	}
}

func TestDDCSetScalesToMonitorMaximum(t *testing.T) {
	dir := t.TempDir()
	fake := newFakeI2C()
	fake.reads[i2cSlaveAddressDDC] = [][]byte{ddcReplyBytes(0, 0x10, 200, 100)}
	stubOpenI2C(t, map[string]*fakeI2C{"i2c-3": fake})
	c := fastDDCClient(dir)

	if err := c.set("3", 0.25); err != nil {
		t.Fatalf("set: %v", err)
	}
	last := fake.writes[len(fake.writes)-1]
	want := buildSetVCPFrame(0x10, 50)
	if !bytes.Equal(last, want) {
		t.Errorf("set frame = % x, want % x (25%% of max 200 = raw 50)", last, want)
	}
}

func TestDDCGetAndSetWithoutTools(t *testing.T) {
	t.Setenv("PATH", t.TempDir())
	dir := t.TempDir()
	fake := newFakeI2C()
	fake.reads[i2cSlaveAddressDDC] = [][]byte{
		ddcReplyBytes(0, 0x10, 100, 40),
		ddcReplyBytes(0, 0x10, 100, 75),
	}
	stubOpenI2C(t, map[string]*fakeI2C{"i2c-5": fake})
	backend := newDDCBackend(fastDDCClient(dir))
	dev := Device{Name: "ddc-5", Key: "ddc-5", Kind: KindDDC, Bus: "5"}

	v, err := backend.read(dev)
	if err != nil {
		t.Fatalf("read: %v", err)
	}
	if v != 0.4 {
		t.Errorf("read = %v, want 0.4", v)
	}
	if err := backend.apply(dev, 0.75); err != nil {
		t.Fatalf("apply: %v", err)
	}
	last := fake.writes[len(fake.writes)-1]
	if !bytes.Equal(last, buildSetVCPFrame(0x10, 75)) {
		t.Errorf("set frame = % x, want raw 75", last)
	}
}

type blockingI2C struct {
	*fakeI2C
	release    chan struct{}
	blockSlave int
	finished   chan struct{}
	once       sync.Once
}

func (b *blockingI2C) Write(data []byte) error {
	if b.slave == b.blockSlave {
		<-b.release
		return fmt.Errorf("released")
	}
	return b.fakeI2C.Write(data)
}

func (b *blockingI2C) Close() error {
	b.once.Do(func() { close(b.finished) })
	return nil
}

func TestProbeDeadlineAbandonsSlowBus(t *testing.T) {
	dir := t.TempDir()
	for _, name := range []string{"i2c-3", "i2c-9"} {
		if err := os.WriteFile(filepath.Join(dir, name), nil, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	display := newFakeI2C()
	display.reads[i2cSlaveAddressEDID] = [][]byte{makeEDIDBlock(0x1E6D, 0x23EA)}
	display.reads[i2cSlaveAddressDDC] = [][]byte{ddcReplyBytes(0, 0x10, 100, 60)}
	release := make(chan struct{})
	slow := &blockingI2C{fakeI2C: newFakeI2C(), release: release, blockSlave: i2cSlaveAddressEDID, finished: make(chan struct{})}
	origOpen := openI2CBus
	openI2CBus = func(path string) (i2cTransport, error) {
		if filepath.Base(path) == "i2c-9" {
			return slow, nil
		}
		return display, nil
	}
	// LIFO: release and wait for the abandoned worker before restoring
	// the seam it reads.
	t.Cleanup(func() { openI2CBus = origOpen })
	t.Cleanup(func() { close(release); <-slow.finished })

	c := fastDDCClient(dir)
	c.probeTimeout = 80 * time.Millisecond
	start := time.Now()
	devs, err := c.enumerate()
	if err != nil {
		t.Fatalf("enumerate: %v", err)
	}
	if elapsed := time.Since(start); elapsed > 500*time.Millisecond {
		t.Errorf("enumerate took %v; slow bus must be abandoned at the probe deadline", elapsed)
	}
	if len(devs) != 1 || devs[0].Name != "ddc-3" {
		t.Errorf("devices = %v, want only ddc-3", devs)
	}
}

func TestEnumeratePrefersDRMBuses(t *testing.T) {
	drmDir := t.TempDir()
	connector := filepath.Join(drmDir, "card1-HDMI-A-1")
	if err := os.MkdirAll(connector, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("i2c-3", filepath.Join(connector, "ddc")); err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	for _, name := range []string{"i2c-3", "i2c-9"} {
		if err := os.WriteFile(filepath.Join(dir, name), nil, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	display := newFakeI2C()
	display.reads[i2cSlaveAddressEDID] = [][]byte{makeEDIDBlock(0x1E6D, 0x23EA)}
	display.reads[i2cSlaveAddressDDC] = [][]byte{ddcReplyBytes(0, 0x10, 100, 60)}
	opened := map[string]bool{}
	origOpen := openI2CBus
	openI2CBus = func(path string) (i2cTransport, error) {
		opened[filepath.Base(path)] = true
		return display, nil
	}
	t.Cleanup(func() { openI2CBus = origOpen })

	c := fastDDCClient(dir)
	c.drmRoot = drmDir
	devs, err := c.enumerate()
	if err != nil {
		t.Fatalf("enumerate: %v", err)
	}
	if len(devs) != 1 || devs[0].Name != "ddc-3" {
		t.Errorf("devices = %v, want only ddc-3", devs)
	}
	if opened["i2c-9"] {
		t.Errorf("i2c-9 must not be probed when DRM already mapped the display bus")
	}
}

func TestSetPacingBeforeNextTransaction(t *testing.T) {
	c := fastDDCClient(t.TempDir())
	c.waitSet = 50 * time.Millisecond
	var sleeps []time.Duration
	c.sleep = func(d time.Duration) { sleeps = append(sleeps, d) }
	fake := newFakeI2C()

	if err := c.setVCP(fake, "3", 0x10, 50, 1); err != nil {
		t.Fatalf("first setVCP: %v", err)
	}
	if len(sleeps) != 0 {
		t.Errorf("first set must not sleep after writing, got sleeps %v", sleeps)
	}
	if err := c.setVCP(fake, "3", 0x10, 60, 1); err != nil {
		t.Fatalf("second setVCP: %v", err)
	}
	if len(sleeps) != 1 || sleeps[0] < 40*time.Millisecond {
		t.Errorf("second set must pace ~50ms before writing, got sleeps %v", sleeps)
	}
	if len(fake.writes) != 2 {
		t.Errorf("writes = %d, want 2", len(fake.writes))
	}
}
