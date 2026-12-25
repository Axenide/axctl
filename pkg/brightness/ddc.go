package brightness

import (
	"encoding/binary"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"golang.org/x/sys/unix"
)

const (
	i2cSlaveAddressDDC  = 0x37
	i2cSlaveAddressEDID = 0x50

	ioctlI2CSlave   = 0x0703
	ioctlI2CTimeout = 0x0702

	vcpBrightness = 0x10

	opcodeGetVCP    = 0x01
	opcodeSetVCP    = 0x03
	opcodeVCPReply  = 0x02
	hostAddressByte = 0x51
	ddcWriteAddress = 0x6e

	ddcGetAttempts   = 3
	ddcProbeAttempts = 1
	// probeTimeout bounds how long enumeration waits for one bus. Some
	// adapters block for ~1s per write on non-display buses (observed on
	// an NVIDIA GPU I2C adapter); without a deadline the slowest bus
	// would dominate every enumeration.
	ddcProbeTimeout = 350 * time.Millisecond
)

// i2cTransport is one open I2C bus speaking to one slave at a time.
type i2cTransport interface {
	SetSlave(addr int) error
	Write(data []byte) error
	Read(data []byte) error
	Close() error
}

type i2cFileTransport struct {
	f *os.File
}

var openI2CBus = func(path string) (i2cTransport, error) {
	f, err := os.OpenFile(path, os.O_RDWR, 0)
	if err != nil {
		return nil, err
	}
	// Bound each bus transaction so a wedged monitor cannot block the
	// daemon forever; the DDC retries layer handles ordinary timeouts.
	_ = unix.IoctlSetInt(int(f.Fd()), ioctlI2CTimeout, 100)
	return &i2cFileTransport{f: f}, nil
}

func (t *i2cFileTransport) SetSlave(addr int) error {
	return unix.IoctlSetInt(int(t.f.Fd()), ioctlI2CSlave, addr)
}

func (t *i2cFileTransport) Write(data []byte) error {
	_, err := t.f.Write(data)
	return err
}

func (t *i2cFileTransport) Read(data []byte) error {
	got := 0
	for got < len(data) {
		n, err := t.f.Read(data[got:])
		got += n
		if err != nil {
			return err
		}
		if n == 0 {
			return fmt.Errorf("short i2c read: %d of %d bytes", got, len(data))
		}
	}
	return nil
}

func (t *i2cFileTransport) Close() error { return t.f.Close() }

// ddcClient speaks DDC/CI (VCP feature commands) to displays over /dev/i2c-*.
// It implements the protocol quirks ddcutil is usually credited for: the
// mandated inter-message waits, XOR checksums, tolerance of leading null
// replies, bounded retries with backoff, and scaling against the maximum
// the monitor itself reports instead of assuming 100.
type ddcClient struct {
	dir          string
	drmRoot      string
	attempts     int
	waitGet      time.Duration
	waitSet      time.Duration
	probeTimeout time.Duration
	sleep        func(time.Duration)

	mu         sync.Mutex
	maxByBus   map[string]uint16
	valueByBus map[string]cacheEntry
	lastTx     map[string]time.Time
	now        func() time.Time
}

func newDDCClient(dir string) *ddcClient {
	return &ddcClient{
		dir:          dir,
		drmRoot:      "/sys/class/drm",
		attempts:     ddcGetAttempts,
		waitGet:      40 * time.Millisecond,
		waitSet:      50 * time.Millisecond,
		probeTimeout: ddcProbeTimeout,
		sleep:        time.Sleep,
		maxByBus:     map[string]uint16{},
		valueByBus:   map[string]cacheEntry{},
		lastTx:       map[string]time.Time{},
		now:          time.Now,
	}
}

// pace waits until at least gap has elapsed since the previous bus
// transaction on this bus, and recordTx stamps a completed transaction.
// Pacing before the next transaction (instead of sleeping after a Set)
// keeps single writes fast while honoring the DDC/CI inter-message gap.
func (c *ddcClient) pace(bus string, gap time.Duration) {
	if gap <= 0 {
		return
	}
	c.mu.Lock()
	last, ok := c.lastTx[bus]
	c.mu.Unlock()
	if !ok {
		return
	}
	if remaining := gap - c.now().Sub(last); remaining > 0 {
		c.sleep(remaining)
	}
}

func (c *ddcClient) recordTx(bus string) {
	c.mu.Lock()
	c.lastTx[bus] = c.now()
	c.mu.Unlock()
}

func ddcChecksumFrame(payload []byte) []byte {
	frame := make([]byte, 0, len(payload)+3)
	frame = append(frame, hostAddressByte, byte(len(payload))|0x80)
	frame = append(frame, payload...)
	var sum byte = ddcWriteAddress
	for _, b := range frame {
		sum ^= b
	}
	return append(frame, sum)
}

func buildGetVCPFrame(vcp byte) []byte {
	return ddcChecksumFrame([]byte{opcodeGetVCP, vcp})
}

func buildSetVCPFrame(vcp byte, value uint16) []byte {
	return ddcChecksumFrame([]byte{opcodeSetVCP, vcp, byte(value >> 8), byte(value)})
}

type vcpReply struct {
	resultCode byte
	vcp        byte
	typ        byte
	max        uint16
	current    uint16
}

func parseVCPReply(data []byte) (vcpReply, error) {
	var r vcpReply
	if len(data) < 11 {
		return r, fmt.Errorf("short DDC reply: %d bytes", len(data))
	}
	if data[0] != 0x6e {
		return r, fmt.Errorf("unexpected DDC reply source byte 0x%02x", data[0])
	}
	var sum byte
	for _, b := range data[:11] {
		sum ^= b
	}
	if sum != 0x50 {
		return r, fmt.Errorf("bad DDC reply checksum")
	}
	if data[2] != opcodeVCPReply {
		return r, fmt.Errorf("unexpected DDC reply opcode 0x%02x", data[2])
	}
	r.resultCode = data[3]
	r.vcp = data[4]
	r.typ = data[5]
	r.max = binary.BigEndian.Uint16(data[6:8])
	r.current = binary.BigEndian.Uint16(data[8:10])
	return r, nil
}

func (c *ddcClient) remember(bus string, r vcpReply) {
	if r.max == 0 {
		return
	}
	c.mu.Lock()
	c.maxByBus[bus] = r.max
	c.valueByBus[bus] = cacheEntry{value: float64(r.current) / float64(r.max), at: c.now()}
	c.mu.Unlock()
}

func (c *ddcClient) cachedMax(bus string) (uint16, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	max, ok := c.maxByBus[bus]
	return max, ok
}

// getVCP performs one logical Get VCP transaction with retries. Some
// monitors answer with a leading null message or take longer than the
// spec wait on the first transaction after standby, hence the extra read
// attempts and retry loop.
func (c *ddcClient) getVCP(t i2cTransport, bus string, vcp byte, attempts int) (vcpReply, error) {
	var lastErr error
	for attempt := 0; attempt < attempts; attempt++ {
		if attempt > 0 {
			c.sleep(time.Duration(attempt) * 50 * time.Millisecond)
		}
		c.pace(bus, c.waitSet)
		if err := t.SetSlave(i2cSlaveAddressDDC); err != nil {
			lastErr = err
			continue
		}
		if err := t.Write(buildGetVCPFrame(vcp)); err != nil {
			lastErr = err
			continue
		}
		c.recordTx(bus)
		c.sleep(c.waitGet)
		for readAttempt := 0; readAttempt < 3; readAttempt++ {
			buf := make([]byte, 11)
			if err := t.Read(buf); err != nil {
				lastErr = err
				break
			}
			reply, err := parseVCPReply(buf)
			if err != nil {
				lastErr = err
				continue
			}
			if reply.resultCode != 0 {
				return reply, fmt.Errorf("monitor reports VCP 0x%02x unsupported (result %d)", vcp, reply.resultCode)
			}
			if reply.vcp != vcp {
				lastErr = fmt.Errorf("VCP reply for 0x%02x does not match request 0x%02x", reply.vcp, vcp)
				continue
			}
			c.recordTx(bus)
			return reply, nil
		}
	}
	if lastErr == nil {
		lastErr = fmt.Errorf("no DDC reply")
	}
	return vcpReply{}, lastErr
}

func (c *ddcClient) setVCP(t i2cTransport, bus string, vcp byte, value uint16, attempts int) error {
	var lastErr error
	for attempt := 0; attempt < attempts; attempt++ {
		if attempt > 0 {
			c.sleep(time.Duration(attempt) * 50 * time.Millisecond)
		}
		c.pace(bus, c.waitSet)
		if err := t.SetSlave(i2cSlaveAddressDDC); err != nil {
			lastErr = err
			continue
		}
		if err := t.Write(buildSetVCPFrame(vcp, value)); err != nil {
			lastErr = err
			continue
		}
		c.recordTx(bus)
		return nil
	}
	return lastErr
}

func readEDID(t i2cTransport) ([]byte, bool) {
	if err := t.SetSlave(i2cSlaveAddressEDID); err != nil {
		return nil, false
	}
	if err := t.Write([]byte{0x00}); err != nil {
		return nil, false
	}
	data := make([]byte, 128)
	if err := t.Read(data); err != nil {
		return nil, false
	}
	if !validEDIDBlock(data) {
		return nil, false
	}
	// Only the base block is used (model identification); reading
	// extension blocks would double the bus time for no benefit here.
	return data, true
}

func validEDIDBlock(data []byte) bool {
	if len(data) < 128 {
		return false
	}
	header := []byte{0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00}
	for i, b := range header {
		if data[i] != b {
			return false
		}
	}
	var sum byte
	for _, b := range data[:128] {
		sum += b
	}
	return sum == 0
}

func edidModel(data []byte) string {
	if len(data) < 18 {
		return ""
	}
	manufacturer := binary.BigEndian.Uint16(data[8:10])
	letters := []byte{
		byte('A' + (manufacturer >> 10 & 0x1f) - 1),
		byte('A' + (manufacturer >> 5 & 0x1f) - 1),
		byte('A' + (manufacturer & 0x1f) - 1),
	}
	for _, l := range letters {
		if l < 'A' || l > 'Z' {
			return ""
		}
	}
	product := binary.LittleEndian.Uint16(data[10:12])
	return fmt.Sprintf("%s:%04X", string(letters), product)
}

func (c *ddcClient) busNumbers() []string {
	entries, err := os.ReadDir(c.dir)
	if err != nil {
		return nil
	}
	var buses []string
	for _, e := range entries {
		name := e.Name()
		if !strings.HasPrefix(name, "i2c-") {
			continue
		}
		num := strings.TrimPrefix(name, "i2c-")
		if _, err := strconv.Atoi(num); err != nil {
			continue
		}
		buses = append(buses, num)
	}
	sort.Slice(buses, func(i, j int) bool {
		a, _ := strconv.Atoi(buses[i])
		b, _ := strconv.Atoi(buses[j])
		return a < b
	})
	return buses
}

// probeBus reports whether the bus talks to a display: a valid EDID, a
// working brightness Get, or both. A display whose firmware rejects the
// brightness VCP is still enumerated (with no value), matching the
// historical ddcutil-detect behavior.
func (c *ddcClient) probeBus(bus string) (Device, bool) {
	path := filepath.Join(c.dir, "i2c-"+bus)
	t, err := openI2CBus(path)
	if err != nil {
		return Device{}, false
	}
	defer t.Close()

	edid, hasEDID := readEDID(t)
	reply, vcpErr := c.getVCP(t, bus, vcpBrightness, ddcProbeAttempts)
	if !hasEDID && vcpErr != nil {
		return Device{}, false
	}

	d := Device{
		Name: "ddc-" + bus,
		Key:  "ddc-" + bus,
		Kind: KindDDC,
		Bus:  bus,
	}
	if hasEDID {
		d.Model = edidModel(edid)
	}
	if vcpErr == nil && reply.max > 0 {
		c.remember(bus, reply)
		v := float64(reply.current) / float64(reply.max)
		d.Brightness = &v
	}
	return d, true
}

// drmBuses returns the numeric I2C buses DRM exposes for its connectors
// (via each connector's `ddc` symlink), sorted numerically. Drivers that
// do not expose it (for example the proprietary NVIDIA driver) yield an
// empty list and enumeration falls back to scanning every bus.
func (c *ddcClient) drmBuses() []string {
	entries, err := os.ReadDir(c.drmRoot)
	if err != nil {
		return nil
	}
	seen := map[string]bool{}
	var buses []string
	for _, e := range entries {
		if !e.IsDir() || !strings.HasPrefix(e.Name(), "card") || !strings.Contains(e.Name(), "-") {
			continue
		}
		link := filepath.Join(c.drmRoot, e.Name(), "ddc")
		target, err := os.Readlink(link)
		if err != nil {
			continue
		}
		base := filepath.Base(strings.TrimSuffix(target, "/"))
		num := strings.TrimPrefix(base, "i2c-")
		if num == base || seen[num] {
			continue
		}
		if _, err := strconv.Atoi(num); err != nil {
			continue
		}
		seen[num] = true
		buses = append(buses, num)
	}
	sort.Slice(buses, func(i, j int) bool {
		a, _ := strconv.Atoi(buses[i])
		b, _ := strconv.Atoi(buses[j])
		return a < b
	})
	return buses
}

type probeResult struct {
	idx    int
	device Device
	found  bool
}

// probeAll probes every bus concurrently but stops waiting after
// probeTimeout: a bus whose driver blocks per-write (some GPU adapters
// stall ~1s per transaction on non-display pins) must not hold the whole
// enumeration hostage. Abandoned workers finish whenever their blocking
// call returns and report to a buffered channel nobody reads.
func (c *ddcClient) probeAll(buses []string) []Device {
	if len(buses) == 0 {
		return []Device{}
	}
	results := make([]Device, len(buses))
	found := make([]bool, len(buses))
	ch := make(chan probeResult, len(buses))
	for i, bus := range buses {
		go func(idx int, busNum string) {
			d, ok := c.probeBus(busNum)
			ch <- probeResult{idx: idx, device: d, found: ok}
		}(i, bus)
	}
	timer := time.NewTimer(c.probeTimeout)
	defer timer.Stop()
	received := 0
collect:
	for received < len(buses) {
		select {
		case r := <-ch:
			received++
			if r.found {
				results[r.idx] = r.device
				found[r.idx] = true
			}
		case <-timer.C:
			break collect
		}
	}
	out := []Device{}
	for i := range buses {
		if found[i] {
			out = append(out, results[i])
		}
	}
	return out
}

func (c *ddcClient) enumerate() ([]Device, error) {
	if drm := c.drmBuses(); len(drm) > 0 {
		out := c.probeAll(drm)
		if len(out) > 0 {
			return out, nil
		}
		// DRM knew buses but none answered as a display: scan the rest
		// before giving up, exactly once.
		probed := map[string]bool{}
		for _, b := range drm {
			probed[b] = true
		}
		var rest []string
		for _, b := range c.busNumbers() {
			if !probed[b] {
				rest = append(rest, b)
			}
		}
		return c.probeAll(rest), nil
	}
	return c.probeAll(c.busNumbers()), nil
}

func (c *ddcClient) get(bus string) (float64, error) {
	path := filepath.Join(c.dir, "i2c-"+bus)
	t, err := openI2CBus(path)
	if err != nil {
		return 0, err
	}
	defer t.Close()
	reply, err := c.getVCP(t, bus, vcpBrightness, c.attempts)
	if err != nil {
		return 0, err
	}
	if reply.max == 0 {
		return 0, fmt.Errorf("monitor on bus %s reports invalid VCP maximum 0", bus)
	}
	c.remember(bus, reply)
	return clamp01(float64(reply.current) / float64(reply.max)), nil
}

func (c *ddcClient) set(bus string, value float64) error {
	max, known := c.cachedMax(bus)
	path := filepath.Join(c.dir, "i2c-"+bus)
	t, err := openI2CBus(path)
	if err != nil {
		return err
	}
	defer t.Close()
	if !known {
		// Learn the monitor's own scale before writing instead of
		// assuming a maximum of 100.
		if reply, gerr := c.getVCP(t, bus, vcpBrightness, c.attempts); gerr == nil && reply.max > 0 {
			c.remember(bus, reply)
			max = reply.max
			known = true
		}
	}
	if !known || max == 0 {
		max = 100
	}
	raw := uint16(int(clamp01(value)*float64(max) + 0.5))
	if err := c.setVCP(t, bus, vcpBrightness, raw, c.attempts); err != nil {
		return err
	}
	c.mu.Lock()
	c.valueByBus[bus] = cacheEntry{value: clamp01(value), at: c.now()}
	c.mu.Unlock()
	return nil
}

// ddcBackend is the native DDC/CI backend. External tools are consulted
// only when the native path fails or finds nothing, and are never required.
type ddcBackend struct {
	client *ddcClient
}

func newDDCBackend(client *ddcClient) *ddcBackend {
	return &ddcBackend{client: client}
}

func (b *ddcBackend) kind() string { return KindDDC }

func (b *ddcBackend) enumerate() ([]Device, error) {
	devs, err := b.client.enumerate()
	if err != nil {
		return nil, err
	}
	if len(devs) > 0 {
		return devs, nil
	}
	// Native probing found no display: give ddcutil a chance only if it
	// happens to be installed (it knows some exotic bus layouts). Its
	// absence is the normal, supported case.
	if _, lookErr := lookPath("ddcutil"); lookErr == nil {
		if fb, fbErr := fallbackEnumerateDDC(); fbErr == nil && len(fb) > 0 {
			return fb, nil
		}
	}
	return devs, nil
}

func (b *ddcBackend) read(d Device) (float64, error) {
	v, err := b.client.get(d.Bus)
	if err == nil {
		return v, nil
	}
	if fb, ferr := fallbackReadDDC(d.Bus); ferr == nil {
		return fb, nil
	}
	if os.IsPermission(err) {
		return 0, fmt.Errorf("opening %s: %w (the daemon user needs the i2c group for /dev/i2c-*)", filepath.Join(b.client.dir, "i2c-"+d.Bus), err)
	}
	return 0, err
}

func (b *ddcBackend) apply(d Device, value float64) error {
	if err := b.client.set(d.Bus, value); err != nil {
		pct := int(clamp01(value)*100 + 0.5)
		if fbErr := fallbackApplyDDC(d.Bus, pct); fbErr == nil {
			return nil
		}
		if os.IsPermission(err) {
			return fmt.Errorf("opening %s: %w (the daemon user needs the i2c group for /dev/i2c-*)", filepath.Join(b.client.dir, "i2c-"+d.Bus), err)
		}
		return err
	}
	return nil
}
