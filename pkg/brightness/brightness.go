package brightness

import (
	"bufio"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"
)

const (
	KindBacklight = "backlight"
	KindDDC       = "ddc"

	defaultEnumerationTTL = 5 * time.Second
	defaultDDCCacheTTL    = 2 * time.Second
	backlightInterval     = 25 * time.Millisecond
	ddcInterval           = 90 * time.Millisecond
)

// Device describes a brightness-controllable output. Internal panels report
// Kind="backlight" backed by /sys/class/backlight/<dev>; external displays
// reached over DDC/CI report Kind="ddc" with Bus set to the /dev/i2c-N index.
//
// Name preserves the historical identifier (for example
// "backlight-amdgpu_bl1" or "ddc-3") so saved values and scripts keep
// working. Key is the canonical monitor identifier used for events and
// matches what the QML front-end keys its monitors by: "backlight" for any
// internal panel, "ddc-<bus>" for an external DDC display.
type Device struct {
	Name       string   `json:"name"`
	Key        string   `json:"key,omitempty"`
	Kind       string   `json:"kind"`
	Bus        string   `json:"bus,omitempty"`
	Model      string   `json:"model,omitempty"`
	Brightness *float64 `json:"brightness,omitempty"`
}

// MonitorKey returns the canonical monitor identifier for a Device.
func MonitorKey(d Device) string {
	if d.Key != "" {
		return d.Key
	}
	if d.Kind == KindDDC {
		return "ddc-" + d.Bus
	}
	return "backlight"
}

// backend is the narrow capability a brightness technology must provide:
// enumerate its devices, read the current normalized value and apply a new
// normalized (0..1) value. Backends are tried natively first; the optional
// external-tool fallback lives inside the native backends, never the other
// way around, so axctl works with no external tools installed.
type backend interface {
	kind() string
	enumerate() ([]Device, error)
	read(d Device) (float64, error)
	apply(d Device, value float64) error
}

// Options carries the knobs a Service needs. The zero value constructs a
// service against the live system (/sys/class/backlight and /dev/i2c-*).
type Options struct {
	BacklightRoot     string
	I2CDevDir         string
	EnumerationTTL    time.Duration
	DDCCacheTTL       time.Duration
	BacklightCoalesce time.Duration
	DDCCoalesce       time.Duration
	// Now supplies the current instant for cache bookkeeping; tests may
	// inject a fake clock. Coalescing timers always run on the real clock.
	Now func() time.Time
	// OnChange, when non-nil, is invoked with the canonical monitor key
	// and the absolute value read back after each successful hardware
	// apply. It is called without any service lock held.
	OnChange func(monitorKey string, value float64)
}

type cacheEntry struct {
	value float64
	at    time.Time
}

// deviceWriter serializes hardware writes for one device. Rapid submissions
// are coalesced: at most the latest pending value is written, and hardware
// applies are spaced by at least interval. A submission made while the
// device is idle applies immediately and synchronously, so single-step
// callers keep the historical blocking semantics and real errors.
type deviceWriter struct {
	mu            sync.Mutex
	backend       backend
	device        Device
	interval      time.Duration
	pending       *float64
	inFlight      bool
	inFlightValue float64
	lastApply     time.Time
	lastErr       error
	timer         *time.Timer
	done          chan struct{}
}

func (w *deviceWriter) pendingValue() (float64, bool) {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.pending == nil {
		return 0, false
	}
	return *w.pending, true
}

// logicalValue returns the value the device is heading to: the queued
// pending value if any, else the value of the apply in flight.
func (w *deviceWriter) logicalValue() (float64, bool) {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.pending != nil {
		return *w.pending, true
	}
	if w.inFlight {
		return w.inFlightValue, true
	}
	return 0, false
}

// Service is the brightness bounded context: it owns enumeration caching,
// logical-value caching and write coalescing so shell clients can fire
// Set/Adjust at slider rate without hammering the hardware or racing
// concurrent hardware transactions. Get/List answer from the logical value
// while a coalesced write is pending.
type Service struct {
	backlight         backend
	ddc               backend
	enumerationTTL    time.Duration
	ddcCacheTTL       time.Duration
	backlightCoalesce time.Duration
	ddcCoalesce       time.Duration
	now               func() time.Time

	mu         sync.Mutex
	enumMu     sync.Mutex
	devices    []Device
	devicesAt  time.Time
	enumGen    uint64
	refreshing bool
	known      map[string]cacheEntry
	writers    map[string]*deviceWriter
	closed     bool

	onChangeMu sync.RWMutex
	onChange   func(monitorKey string, value float64)
}

func NewService(opts *Options) *Service {
	if opts == nil {
		opts = &Options{}
	}
	root := opts.BacklightRoot
	if root == "" {
		root = "/sys/class/backlight"
	}
	i2cDir := opts.I2CDevDir
	if i2cDir == "" {
		i2cDir = "/dev"
	}
	s := &Service{
		enumerationTTL:    opts.EnumerationTTL,
		ddcCacheTTL:       opts.DDCCacheTTL,
		backlightCoalesce: opts.BacklightCoalesce,
		ddcCoalesce:       opts.DDCCoalesce,
		now:               opts.Now,
		known:             map[string]cacheEntry{},
		writers:           map[string]*deviceWriter{},
	}
	if s.enumerationTTL <= 0 {
		s.enumerationTTL = defaultEnumerationTTL
	}
	if s.ddcCacheTTL <= 0 {
		s.ddcCacheTTL = defaultDDCCacheTTL
	}
	if s.backlightCoalesce <= 0 {
		s.backlightCoalesce = backlightInterval
	}
	if s.ddcCoalesce <= 0 {
		s.ddcCoalesce = ddcInterval
	}
	if s.now == nil {
		s.now = time.Now
	}
	s.backlight = newBacklightBackend(root)
	s.ddc = newDDCBackend(newDDCClient(i2cDir))
	if opts.OnChange != nil {
		s.onChange = opts.OnChange
	}
	return s
}

// SetOnChange registers the callback invoked after each successful hardware
// apply. The server registers it once at construction.
func (s *Service) SetOnChange(fn func(monitorKey string, value float64)) {
	s.onChangeMu.Lock()
	defer s.onChangeMu.Unlock()
	s.onChange = fn
}

func (s *Service) emitChange(key string, value float64) {
	s.onChangeMu.RLock()
	fn := s.onChange
	s.onChangeMu.RUnlock()
	if fn != nil {
		fn(key, value)
	}
}

func (s *Service) backendFor(d Device) backend {
	if d.Kind == KindDDC {
		return s.ddc
	}
	return s.backlight
}

func (s *Service) coalesceInterval(kind string) time.Duration {
	if kind == KindDDC {
		return s.ddcCoalesce
	}
	return s.backlightCoalesce
}

// enumerated returns the cached device list, re-enumerating only when the
// cache is empty or older than the enumeration TTL. Native enumeration is
// the expensive part (DDC bus probing), so caching it is what makes
// List/Get cheap under shell polling.
func (s *Service) enumerated() ([]Device, error) {
	s.enumMu.Lock()
	defer s.enumMu.Unlock()

	s.mu.Lock()
	fresh := len(s.devices) > 0 && s.now().Sub(s.devicesAt) < s.enumerationTTL
	cached := s.devices
	gen := s.enumGen
	s.mu.Unlock()
	if fresh {
		return cloneDevices(cached), nil
	}

	// Enumerate without holding s.mu: probing hardware can be slow and
	// must not block logical-value updates from concurrent submits.
	var all []Device
	for _, b := range []backend{s.backlight, s.ddc} {
		devs, err := b.enumerate()
		if err != nil {
			continue
		}
		if len(devs) > 0 {
			s.mu.Lock()
			for _, d := range devs {
				if d.Brightness != nil {
					s.known[d.Name] = cacheEntry{value: *d.Brightness, at: s.now()}
				}
			}
			s.mu.Unlock()
		}
		all = append(all, devs...)
	}
	if all == nil {
		all = []Device{}
	}

	s.mu.Lock()
	if s.enumGen == gen {
		s.devices = all
		s.devicesAt = s.now()
	}
	s.mu.Unlock()
	return cloneDevices(all), nil
}

func cloneDevices(in []Device) []Device {
	out := make([]Device, len(in))
	copy(out, in)
	return out
}

func (s *Service) invalidateEnumeration() {
	s.mu.Lock()
	s.devices = nil
	s.devicesAt = time.Time{}
	s.enumGen++
	s.mu.Unlock()
}

// Warm enumerates devices in the background so the first client request
// does not pay the cold probing cost. The daemon calls it at startup.
func (s *Service) Warm() {
	go func() { _, _ = s.enumerated() }()
}

func (s *Service) cachedDevices() []Device {
	s.mu.Lock()
	defer s.mu.Unlock()
	return cloneDevices(s.devices)
}

func (s *Service) refreshAsync() {
	s.mu.Lock()
	if s.refreshing || len(s.devices) == 0 {
		s.mu.Unlock()
		return
	}
	s.refreshing = true
	s.mu.Unlock()
	go func() {
		defer func() {
			s.mu.Lock()
			s.refreshing = false
			s.mu.Unlock()
		}()
		_, _ = s.enumerated()
	}()
}

// listDevices returns the cached enumeration immediately when one exists
// (refreshing it in the background once stale), and only blocks on a
// blocking enumeration when nothing has been discovered yet.
func (s *Service) listDevices() ([]Device, error) {
	s.mu.Lock()
	if len(s.devices) > 0 {
		stale := s.now().Sub(s.devicesAt) >= s.enumerationTTL
		devs := cloneDevices(s.devices)
		s.mu.Unlock()
		if stale {
			s.refreshAsync()
		}
		return devs, nil
	}
	s.mu.Unlock()
	return s.enumerated()
}

// List returns every known device with its current normalized value when
// readable. The result is never nil.
func (s *Service) List() ([]Device, error) {
	devs, err := s.listDevices()
	if err != nil {
		return []Device{}, err
	}
	for i := range devs {
		if v, ok := s.valueFor(devs[i]); ok {
			vv := v
			devs[i].Brightness = &vv
		}
	}
	return devs, nil
}

// ListFiltered returns the devices an RPC filter would select, with values.
func (s *Service) ListFiltered(name string) ([]Device, error) {
	if name == "" {
		return s.List()
	}
	targets, err := s.ResolveTargets(name)
	if err != nil {
		return nil, err
	}
	for i := range targets {
		if v, ok := s.valueFor(targets[i]); ok {
			vv := v
			targets[i].Brightness = &vv
		}
	}
	return targets, nil
}

func selectDevices(all []Device, name string) ([]Device, bool) {
	if name == "backlight" {
		var out []Device
		for _, d := range all {
			if d.Kind == KindBacklight {
				out = append(out, d)
			}
		}
		return out, len(out) > 0
	}
	for _, d := range all {
		if d.Name == name {
			return []Device{d}, true
		}
	}
	return nil, false
}

// ResolveTargets maps a monitor selector to concrete devices: "" and "all"
// select everything, "backlight" selects every internal panel, anything
// else must match a device Name.
//
// A selector the cached enumeration can already satisfy is resolved from
// the cache regardless of its age: slider-rate Set/Get/Adjust calls must
// never pay a hardware re-probe just because the enumeration TTL expired.
// A blocking enumeration happens only on a cache miss (nothing discovered
// yet, or the named device is unknown), and List drives TTL refreshes.
func (s *Service) ResolveTargets(name string) ([]Device, error) {
	if name == "" || name == "all" {
		if cached := s.cachedDevices(); len(cached) > 0 {
			return cached, nil
		}
		return s.enumerated()
	}
	if selected, ok := selectDevices(s.cachedDevices(), name); ok {
		return selected, nil
	}
	all, err := s.enumerated()
	if err != nil {
		return nil, err
	}
	if selected, ok := selectDevices(all, name); ok {
		return selected, nil
	}
	if name == "backlight" {
		return nil, fmt.Errorf("no internal backlight devices")
	}
	return nil, fmt.Errorf("monitor %q not found", name)
}

// valueFor returns the best current value for d without failing the caller:
// a pending coalesced value wins, then a fresh cached DDC value, then a
// hardware read (always for backlight, whose sysfs read is cheap). The
// second result is false when no value is available.
func (s *Service) valueFor(d Device) (float64, bool) {
	s.mu.Lock()
	w := s.writers[d.Name]
	s.mu.Unlock()
	if w != nil {
		if v, ok := w.logicalValue(); ok {
			return v, true
		}
	}

	s.mu.Lock()
	entry, known := s.known[d.Name]
	s.mu.Unlock()
	fresh := known && s.now().Sub(entry.at) < s.ddcCacheTTL
	if fresh && d.Kind == KindDDC {
		return entry.value, true
	}

	v, err := s.backendFor(d).read(d)
	if err != nil {
		if known && d.Kind == KindBacklight {
			return entry.value, true
		}
		return 0, false
	}
	s.mu.Lock()
	s.known[d.Name] = cacheEntry{value: v, at: s.now()}
	s.mu.Unlock()
	return v, true
}

// Get returns the current normalized (0..1) value for the first device the
// selector resolves to.
func (s *Service) Get(name string) (float64, error) {
	targets, err := s.ResolveTargets(name)
	if err != nil {
		return 0, err
	}
	d := targets[0]
	if v, ok := s.valueFor(d); ok {
		return v, nil
	}
	_, readErr := s.backendFor(d).read(d)
	if readErr != nil {
		return 0, readErr
	}
	return 0, fmt.Errorf("no brightness value available")
}

func (s *Service) writerFor(d Device) *deviceWriter {
	s.mu.Lock()
	defer s.mu.Unlock()
	if w, ok := s.writers[d.Name]; ok {
		return w
	}
	w := &deviceWriter{
		backend:  s.backendFor(d),
		device:   d,
		interval: s.coalesceInterval(d.Kind),
		done:     make(chan struct{}),
	}
	close(w.done)
	s.writers[d.Name] = w
	return w
}

// submit records value as the device's logical value and either applies it
// synchronously (device idle and outside the coalescing interval) or queues
// it as the pending value a timer will apply, coalescing any number of
// rapid submissions into the latest one.
func (s *Service) submit(d Device, value float64) error {
	value = clamp01(value)
	w := s.writerFor(d)

	s.mu.Lock()
	s.known[d.Name] = cacheEntry{value: value, at: s.now()}
	closed := s.closed
	s.mu.Unlock()

	w.mu.Lock()
	if closed || (!w.inFlight && w.pending == nil && (w.lastApply.IsZero() || s.now().Sub(w.lastApply) >= w.interval)) {
		w.inFlight = true
		w.inFlightValue = value
		w.done = make(chan struct{})
		done := w.done
		w.mu.Unlock()
		err := w.backend.apply(w.device, value)
		s.finishApply(w, value, err)
		<-done
		return err
	}
	queued := value
	w.pending = &queued
	if !w.inFlight && w.timer == nil && !closed {
		wait := w.interval - s.now().Sub(w.lastApply)
		if wait < 0 {
			wait = 0
		}
		w.timer = time.AfterFunc(wait, func() { s.fireWriter(w) })
	}
	w.mu.Unlock()
	return nil
}

func (s *Service) fireWriter(w *deviceWriter) {
	w.mu.Lock()
	w.timer = nil
	if w.inFlight || w.pending == nil {
		w.mu.Unlock()
		return
	}
	value := *w.pending
	w.pending = nil
	w.inFlight = true
	w.inFlightValue = value
	w.done = make(chan struct{})
	done := w.done
	w.mu.Unlock()

	err := w.backend.apply(w.device, value)
	s.finishApply(w, value, err)
	<-done
}

// finishApply records the outcome of one hardware apply, schedules the next
// pending value if one queued meanwhile, and emits the change event with
// the value read back (backlight sysfs readback is cheap; for DDC the
// accepted value is authoritative enough and a readback would double the
// bus traffic the coalescing exists to avoid).
func (s *Service) finishApply(w *deviceWriter, value float64, err error) {
	s.mu.Lock()
	w.mu.Lock()
	w.inFlight = false
	w.lastApply = s.now()
	w.lastErr = err
	done := w.done
	hasPending := w.pending != nil
	if err != nil {
		s.invalidateEnumerationLocked()
		if !hasPending {
			delete(s.known, w.device.Name)
		}
	}
	schedule := hasPending && !s.closed
	if schedule && w.timer == nil {
		w.timer = time.AfterFunc(w.interval, func() { s.fireWriter(w) })
	}
	w.mu.Unlock()
	s.mu.Unlock()
	close(done)

	if err != nil {
		return
	}
	reported := value
	if w.device.Kind == KindBacklight {
		if v, readErr := w.backend.read(w.device); readErr == nil {
			reported = v
		}
	}
	s.emitChange(MonitorKey(w.device), reported)
}

func (s *Service) invalidateEnumerationLocked() {
	s.devices = nil
	s.devicesAt = time.Time{}
	s.enumGen++
}

// Set applies an absolute normalized value to the selected device(s). A
// submission coalesced behind an in-flight or recent apply is accepted and
// returns nil; its eventual outcome is reported through the change event
// (or the next Get/List re-reading the hardware). Use Flush to force a
// pending value to the hardware and observe its real result.
func (s *Service) Set(name string, value float64) error {
	targets, err := s.ResolveTargets(name)
	if err != nil {
		return err
	}
	if len(targets) == 0 {
		return fmt.Errorf("no monitors available")
	}
	var firstErr error
	for _, d := range targets {
		if err := s.submit(d, value); err != nil && firstErr == nil {
			firstErr = err
		}
	}
	return firstErr
}

// Adjust adds a relative delta (clamped to [0.05, 1]) based on the logical
// current value, so rapid successive adjusts accumulate correctly without
// a hardware read each.
func (s *Service) Adjust(name string, delta float64) error {
	targets, err := s.ResolveTargets(name)
	if err != nil {
		return err
	}
	for _, d := range targets {
		cur, ok := s.valueFor(d)
		if !ok {
			continue
		}
		v := clamp(cur+delta, 0.05, 1)
		if err := s.submit(d, v); err != nil {
			return err
		}
	}
	return nil
}

// Flush forces every pending coalesced value for the selected device(s) to
// the hardware now and returns the real outcome. With no pending value it
// is a no-op for that device.
func (s *Service) Flush(name string) error {
	targets, err := s.ResolveTargets(name)
	if err != nil {
		return err
	}
	for _, d := range targets {
		if err := s.flushDevice(s.writerFor(d)); err != nil {
			return err
		}
	}
	return nil
}

func (s *Service) flushDevice(w *deviceWriter) error {
	for {
		w.mu.Lock()
		if w.timer != nil {
			w.timer.Stop()
			w.timer = nil
		}
		if w.inFlight {
			done := w.done
			w.mu.Unlock()
			<-done
			continue
		}
		if w.pending == nil {
			w.mu.Unlock()
			return nil
		}
		value := *w.pending
		w.pending = nil
		w.inFlight = true
		w.inFlightValue = value
		w.done = make(chan struct{})
		done := w.done
		w.mu.Unlock()

		err := w.backend.apply(w.device, value)
		s.finishApply(w, value, err)
		<-done
		return err
	}
}

// Close flushes pending values best-effort and stops coalescing timers.
// Submissions after Close apply synchronously.
func (s *Service) Close() {
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return
	}
	s.closed = true
	writers := make([]*deviceWriter, 0, len(s.writers))
	for _, w := range s.writers {
		writers = append(writers, w)
	}
	s.mu.Unlock()

	for _, w := range writers {
		_ = s.flushDevice(w)
	}
}

func clamp(v, lo, hi float64) float64 {
	if v < lo {
		return lo
	}
	if v > hi {
		return hi
	}
	return v
}

func clamp01(v float64) float64 { return clamp(v, 0, 1) }

func brightnessSaveFile() (string, error) {
	dir, err := os.UserConfigDir()
	if err != nil {
		return "", err
	}
	dir = filepath.Join(dir, "axctl")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	return filepath.Join(dir, "brightness.tsv"), nil
}

func readSavedBrightness() (map[string]float64, error) {
	path, err := brightnessSaveFile()
	if err != nil {
		return nil, err
	}
	f, err := os.Open(path)
	if err != nil {
		if os.IsNotExist(err) {
			return map[string]float64{}, nil
		}
		return nil, err
	}
	defer f.Close()
	out := map[string]float64{}
	sc := bufio.NewScanner(f)
	for sc.Scan() {
		line := sc.Text()
		idx := strings.IndexByte(line, '\t')
		if idx < 0 {
			continue
		}
		name := line[:idx]
		pct, err := strconv.ParseFloat(line[idx+1:], 64)
		if err != nil {
			continue
		}
		out[name] = pct
	}
	return out, sc.Err()
}

func writeSavedBrightness(values map[string]float64) error {
	path, err := brightnessSaveFile()
	if err != nil {
		return err
	}
	f, err := os.Create(path)
	if err != nil {
		return err
	}
	defer f.Close()
	w := bufio.NewWriter(f)
	for name, pct := range values {
		if _, err := fmt.Fprintf(w, "%s\t%.0f\n", name, pct); err != nil {
			return err
		}
	}
	return w.Flush()
}

// Save snapshots the current logical value of the selected device(s).
func (s *Service) Save(name string) error {
	saved, err := readSavedBrightness()
	if err != nil {
		return err
	}
	devices, err := s.ResolveTargets(name)
	if err != nil {
		return err
	}
	for _, d := range devices {
		if v, ok := s.valueFor(d); ok {
			saved[d.Name] = v * 100
		}
	}
	return writeSavedBrightness(saved)
}

// Restore applies previously saved values. An empty name restores every
// saved entry in name order; a specific name restores only that device.
func (s *Service) Restore(name string) error {
	saved, err := readSavedBrightness()
	if err != nil {
		return err
	}
	if name == "" || name == "all" {
		names := make([]string, 0, len(saved))
		for n := range saved {
			names = append(names, n)
		}
		sort.Strings(names)
		for _, n := range names {
			if err := s.Set(n, saved[n]/100); err != nil {
				return err
			}
		}
		return nil
	}
	pct, ok := saved[name]
	if !ok {
		return fmt.Errorf("no saved brightness for %q", name)
	}
	return s.Set(name, pct/100)
}
