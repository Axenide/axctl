package clipboard

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"maps"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"golang.org/x/sys/unix"
)

const (
	MaxBytes        = 16 << 20
	MaxFormats      = 16
	maxMIMEBytes    = 4096
	transferTimeout = 3 * time.Second
	setupTimeout    = 3 * time.Second
)

var ErrUnavailable = errors.New("Wayland clipboard requires a seat and ext-data-control or wlr-data-control")

type offer struct {
	mimes     []string
	overflow  bool
	sensitive bool
	own       uint32
}

type Manager struct {
	wire                                *wire
	mu                                  sync.Mutex
	ctx                                 context.Context
	cancel                              context.CancelFunc
	done                                chan struct{}
	err                                 error
	onCopy                              func(map[string][]byte)
	registry, seatName, manager, device uint32
	nextID                              uint32
	freeIDs                             []uint32
	offers                              map[uint32]*offer
	activeOffer                         uint32
	sources                             map[uint32]map[string][]byte
	currentSource                       uint32
	marker                              string
	syncs                               map[uint32]chan struct{}
	snapshot                            map[string][]byte
	generation                          uint64
	cancelCapture                       context.CancelFunc
	outgoing                            chan struct{}
}

// Open connects to the Wayland clipboard. The context bounds setup; Close ends the session.
func Open(ctx context.Context, onCopy func(map[string][]byte)) (*Manager, error) {
	ctx, cancel := context.WithTimeout(ctx, setupTimeout)
	defer cancel()
	display := os.Getenv("WAYLAND_DISPLAY")
	if display == "" {
		display = "wayland-0"
	}
	if !filepath.IsAbs(display) {
		dir := os.Getenv("XDG_RUNTIME_DIR")
		if dir == "" {
			return nil, errors.New("XDG_RUNTIME_DIR is not set")
		}
		display = filepath.Join(dir, display)
	}
	var dialer net.Dialer
	conn, err := dialer.DialContext(ctx, "unix", display)
	if err != nil {
		return nil, err
	}
	w, err := newWire(conn.(*net.UnixConn))
	if err != nil {
		_ = conn.Close()
		return nil, err
	}
	stop := context.AfterFunc(ctx, func() { _ = conn.Close() })
	started := false
	defer func() {
		stop()
		if !started {
			w.releaseFDs()
			_ = conn.Close()
		}
	}()
	var token [16]byte
	if _, err := rand.Read(token[:]); err != nil {
		return nil, err
	}
	life, end := context.WithCancel(context.Background())
	m := &Manager{
		wire: w, ctx: life, cancel: end, done: make(chan struct{}), onCopy: onCopy,
		nextID: 1, marker: "application/x-axctl-clipboard-" + hex.EncodeToString(token[:]) + "-",
		offers: make(map[uint32]*offer), sources: make(map[uint32]map[string][]byte),
		syncs: make(map[uint32]chan struct{}), outgoing: make(chan struct{}, MaxFormats),
	}
	if err := m.setup(ctx); err != nil {
		end()
		if ctx.Err() != nil {
			return nil, ctx.Err()
		}
		return nil, err
	}
	if !stop() || ctx.Err() != nil {
		end()
		return nil, ctx.Err()
	}
	started = true
	go m.run()
	return m, nil
}

func (m *Manager) alloc() uint32 {
	if n := len(m.freeIDs); n != 0 {
		id := m.freeIDs[n-1]
		m.freeIDs = m.freeIDs[:n-1]
		return id
	}
	m.nextID++
	return m.nextID
}

func (m *Manager) send(ctx context.Context, id uint32, op uint16, body []byte, fd int) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	deadline := time.Now().Add(transferTimeout)
	if d, ok := ctx.Deadline(); ok && d.Before(deadline) {
		deadline = d
	}
	err := m.wire.send(deadline, id, op, body, fd)
	if err != nil {
		_ = m.wire.conn.Close()
	}
	return err
}

func (m *Manager) setup(ctx context.Context) error {
	const ext = "ext_data_control_manager_v1"
	const wlr = "zwlr_data_control_manager_v1"
	registry, syncID := m.alloc(), m.alloc()
	if err := m.send(ctx, 1, 1, words(registry), -1); err != nil {
		return err
	}
	if err := m.send(ctx, 1, 0, words(syncID), -1); err != nil {
		return err
	}
	var seats, exts, wlrs []uint32
	for {
		msg, err := m.wire.read()
		if err != nil {
			return err
		}
		if msg.id == syncID && msg.op == 0 {
			break
		}
		if msg.id == 1 && msg.op == 0 {
			return displayError(msg.body)
		}
		if msg.id != registry {
			continue
		}
		switch msg.op {
		case 0:
			if len(msg.body) < 4 {
				return errProtocol
			}
			name := order.Uint32(msg.body)
			iface, rest, err := readString(msg.body[4:])
			if err != nil || len(rest) != 4 {
				return errProtocol
			}
			if order.Uint32(rest) == 0 {
				continue
			}
			switch iface {
			case "wl_seat":
				seats = append(seats, name)
			case ext:
				exts = append(exts, name)
			case wlr:
				wlrs = append(wlrs, name)
			}
		case 1:
			name, err := objectID(msg.body)
			if err != nil {
				return err
			}
			seats = slices.DeleteFunc(seats, func(id uint32) bool { return id == name })
			exts = slices.DeleteFunc(exts, func(id uint32) bool { return id == name })
			wlrs = slices.DeleteFunc(wlrs, func(id uint32) bool { return id == name })
		}
	}
	if len(seats) == 0 || (len(exts) == 0 && len(wlrs) == 0) {
		return ErrUnavailable
	}
	iface, globals := ext, exts
	if len(globals) == 0 {
		iface, globals = wlr, wlrs
	}
	seat := m.alloc()
	m.seatName, m.manager, m.device = seats[0], m.alloc(), m.alloc()
	bind := func(name uint32, iface string, id uint32) error {
		body := appendString(words(name), iface)
		return m.send(ctx, registry, 0, append(body, words(1, id)...), -1)
	}
	if err := bind(m.seatName, "wl_seat", seat); err != nil {
		return err
	}
	if err := bind(globals[0], iface, m.manager); err != nil {
		return err
	}
	m.registry = registry
	return m.send(ctx, m.manager, 1, words(m.device, seat), -1)
}

// Snapshot returns an independent copy of the current captured or owned selection.
func (m *Manager) Snapshot() map[string][]byte {
	m.mu.Lock()
	data := m.snapshot
	m.mu.Unlock()
	return clone(data)
}

// Types returns the sorted MIME names without copying clipboard payloads.
func (m *Manager) Types() []string {
	m.mu.Lock()
	data := m.snapshot
	m.mu.Unlock()
	types := make([]string, 0, len(data))
	for mime := range data {
		types = append(types, mime)
	}
	slices.Sort(types)
	return types
}

func (m *Manager) Err() error {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.err
}

func clone(formats map[string][]byte) map[string][]byte {
	if formats == nil {
		return nil
	}
	out := make(map[string][]byte, len(formats))
	for mime, data := range formats {
		out[mime] = slices.Clone(data)
	}
	return out
}

// Copy takes ownership of the selection. Passing no formats clears it.
func (m *Manager) Copy(ctx context.Context, formats map[string][]byte) error {
	ctx, cancel := context.WithTimeout(ctx, transferTimeout)
	defer cancel()
	if len(formats) > MaxFormats {
		return fmt.Errorf("clipboard supports at most %d formats", MaxFormats)
	}
	total := 0
	for mime, data := range formats {
		if IsSensitiveMIME(mime) {
			return errors.New("clipboard format marks the selection as sensitive")
		}
		if !validMIME(mime) || strings.HasPrefix(mime, m.marker) {
			return errors.New("invalid clipboard format")
		}
		if len(data) > MaxBytes-total {
			return fmt.Errorf("clipboard payload exceeds %d bytes", MaxBytes)
		}
		total += len(data)
	}
	formats = clone(formats)
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.ctx.Err() != nil {
		if m.err != nil {
			return m.err
		}
		return net.ErrClosed
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	m.invalidateCapture()
	return m.publish(ctx, formats)
}

func validMIME(mime string) bool {
	return len(mime) > 0 && len(mime) <= maxMIMEBytes && !strings.ContainsRune(mime, 0)
}

// IsSensitiveMIME reports whether the format marks a selection as sensitive.
func IsSensitiveMIME(mime string) bool {
	return strings.EqualFold(mime, "x-kde-passwordManagerHint") ||
		strings.EqualFold(mime, "application/x-kde-passwordManagerHint")
}

func (m *Manager) publish(ctx context.Context, formats map[string][]byte) error {
	if len(formats) == 0 {
		if err := m.send(ctx, m.device, 0, words(0), -1); err != nil {
			return err
		}
		m.snapshot, m.currentSource = nil, 0
		return nil
	}
	id := m.alloc()
	if err := m.send(ctx, m.manager, 0, words(id), -1); err != nil {
		return err
	}
	committed := false
	defer func() {
		if !committed {
			_ = m.send(m.ctx, id, 1, nil, -1)
		}
	}()
	for _, mime := range slices.Sorted(maps.Keys(formats)) {
		if err := m.send(ctx, id, 0, appendString(nil, mime), -1); err != nil {
			return err
		}
	}
	marker := fmt.Sprintf("%s%d", m.marker, id)
	if err := m.send(ctx, id, 0, appendString(nil, marker), -1); err != nil {
		return err
	}
	if err := m.send(ctx, m.device, 0, words(id), -1); err != nil {
		return err
	}
	committed = true
	m.sources[id] = formats
	m.snapshot, m.currentSource = formats, id
	return nil
}

func (m *Manager) invalidateCapture() {
	m.generation++
	if m.cancelCapture != nil {
		m.cancelCapture()
		m.cancelCapture = nil
	}
}

func (m *Manager) Close() error {
	m.cancel()
	_ = m.wire.conn.Close()
	<-m.done
	return nil
}

func (m *Manager) run() {
	defer close(m.done)
	defer m.wire.releaseFDs()
	defer m.wire.conn.Close()
	for {
		msg, err := m.wire.read()
		m.mu.Lock()
		if err == nil {
			err = m.handle(msg)
		}
		if err != nil {
			m.err = err
			m.invalidateCapture()
			m.snapshot = nil
			m.cancel()
			m.mu.Unlock()
			return
		}
		m.mu.Unlock()
	}
}

func (m *Manager) handle(msg message) error {
	switch msg.id {
	case 1:
		switch msg.op {
		case 0:
			return displayError(msg.body)
		case 1:
			id, err := objectID(msg.body)
			if err != nil || id < 2 || id > m.nextID {
				return errProtocol
			}
			m.freeIDs = append(m.freeIDs, id)
		}
		return nil
	case m.registry:
		if msg.op == 1 {
			name, err := objectID(msg.body)
			if err != nil {
				return err
			}
			if name == m.seatName {
				return ErrUnavailable
			}
		}
		return nil
	case m.device:
		return m.handleDevice(msg)
	}
	if done, ok := m.syncs[msg.id]; ok {
		if msg.op != 0 || len(msg.body) != 4 {
			return errProtocol
		}
		delete(m.syncs, msg.id)
		close(done)
		return nil
	}
	if data, ok := m.sources[msg.id]; ok {
		return m.handleSource(msg, data)
	}
	if o, ok := m.offers[msg.id]; ok {
		if msg.op != 0 {
			return errProtocol
		}
		mime, rest, err := readString(msg.body)
		if err != nil || len(rest) != 0 {
			return errProtocol
		}
		if IsSensitiveMIME(mime) {
			o.sensitive = true
		} else if suffix, ok := strings.CutPrefix(mime, m.marker); ok {
			if id, err := strconv.ParseUint(suffix, 10, 32); err == nil {
				o.own = uint32(id)
			}
		} else if !validMIME(mime) {
			o.overflow = true
		} else if !slices.Contains(o.mimes, mime) {
			if len(o.mimes) == MaxFormats {
				o.overflow = true
			} else {
				o.mimes = append(o.mimes, mime)
			}
		}
	}
	return nil
}

func (m *Manager) handleDevice(msg message) error {
	switch msg.op {
	case 0:
		id, err := objectID(msg.body)
		if err != nil || id < serverIDStart || m.offers[id] != nil {
			return errProtocol
		}
		m.offers[id] = &offer{}
	case 1:
		id, err := objectID(msg.body)
		if err != nil {
			return err
		}
		if err := m.destroyOffer(m.activeOffer); err != nil {
			return err
		}
		m.activeOffer = id
		m.invalidateCapture()
		if id == 0 {
			m.snapshot, m.currentSource = nil, 0
			return nil
		}
		o := m.offers[id]
		if o == nil {
			return errProtocol
		}
		if o.own != 0 {
			if data := m.sources[o.own]; data != nil {
				m.snapshot, m.currentSource = data, o.own
			}
			return nil
		}
		m.snapshot, m.currentSource = nil, 0
		if !o.overflow && !o.sensitive && len(o.mimes) != 0 {
			ctx, cancel := context.WithTimeout(m.ctx, transferTimeout)
			m.cancelCapture = cancel
			go m.capture(ctx, cancel, m.generation, id, slices.Clone(o.mimes))
		}
	case 2:
		return ErrUnavailable
	case 3:
		id, err := objectID(msg.body)
		if err != nil {
			return err
		}
		return m.destroyOffer(id)
	}
	return nil
}

func (m *Manager) destroyOffer(id uint32) error {
	if id == 0 {
		return nil
	}
	if m.offers[id] == nil {
		return errProtocol
	}
	delete(m.offers, id)
	return m.send(m.ctx, id, 1, nil, -1)
}

func (m *Manager) handleSource(msg message, data map[string][]byte) error {
	switch msg.op {
	case 0:
		fd, err := m.wire.takeFD()
		if err != nil {
			return err
		}
		mime, rest, err := readString(msg.body)
		if err != nil || len(rest) != 0 {
			_ = unix.Close(fd)
			return errProtocol
		}
		payload, ok := data[mime]
		if !ok {
			_ = unix.Close(fd)
			return nil
		}
		select {
		case m.outgoing <- struct{}{}:
			go m.serve(fd, payload)
		default:
			_ = unix.Close(fd)
		}
	case 1:
		delete(m.sources, msg.id)
		if m.currentSource == msg.id {
			m.snapshot, m.currentSource = nil, 0
		}
		return m.send(m.ctx, msg.id, 1, nil, -1)
	}
	return nil
}
