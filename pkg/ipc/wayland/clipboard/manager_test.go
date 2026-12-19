package clipboard

import (
	"bytes"
	"context"
	"errors"
	"io"
	"net"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"
)

type mockCompositor struct {
	t               *testing.T
	w               *wire
	device, manager uint32
}

func (s *mockCompositor) recv(id uint32, op uint16) message {
	s.t.Helper()
	msg, err := s.w.read()
	if err != nil || msg.id != id || msg.op != op {
		s.t.Fatalf("received %d:%d (%x), expected %d:%d: %v", msg.id, msg.op, msg.body, id, op, err)
	}
	return msg
}

func (s *mockCompositor) send(id uint32, op uint16, body []byte, fd int) {
	s.t.Helper()
	if err := s.w.send(time.Now().Add(time.Second), id, op, body, fd); err != nil {
		s.t.Fatal(err)
	}
}

func (s *mockCompositor) offer(id uint32, mimes ...string) {
	s.send(s.device, 0, words(id), -1)
	for _, mime := range mimes {
		s.send(id, 0, appendString(nil, mime), -1)
	}
	s.send(s.device, 1, words(id), -1)
}

func (s *mockCompositor) barrier() {
	s.t.Helper()
	id := order.Uint32(s.recv(1, 0).body)
	s.send(id, 0, words(0), -1)
	s.send(1, 1, words(id), -1)
}

func (s *mockCompositor) source(n int) (uint32, []string) {
	s.t.Helper()
	source := order.Uint32(s.recv(s.manager, 0).body)
	mimes := make([]string, 0, n)
	for range n {
		mime, _, err := readString(s.recv(source, 0).body)
		if err != nil {
			s.t.Fatal(err)
		}
		mimes = append(mimes, mime)
	}
	if selected := order.Uint32(s.recv(s.device, 0).body); selected != source {
		s.t.Fatalf("selected %d, expected %d", selected, source)
	}
	return source, mimes
}

func startMock(t *testing.T, interfaces []string, onCopy func(map[string][]byte)) (*Manager, *mockCompositor) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "wl")
	t.Setenv("WAYLAND_DISPLAY", path)
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: path, Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	type result struct {
		m   *Manager
		err error
	}
	started := make(chan result)
	go func() {
		m, err := Open(ctx, onCopy)
		select {
		case started <- result{m, err}:
		case <-ctx.Done():
			if m != nil {
				_ = m.Close()
			}
		}
	}()
	_ = listener.SetDeadline(time.Now().Add(time.Second))
	conn, err := listener.AcceptUnix()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close() })
	_ = conn.SetReadDeadline(time.Now().Add(2 * time.Second))
	w, err := newWire(conn)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(w.releaseFDs)
	s := &mockCompositor{t: t, w: w}
	registry := order.Uint32(s.recv(1, 1).body)
	syncID := order.Uint32(s.recv(1, 0).body)
	for i, iface := range append([]string{"wl_seat"}, interfaces...) {
		body := appendString(words(uint32(i+1)), iface)
		s.send(registry, 0, append(body, words(2)...), -1)
	}
	s.send(syncID, 0, words(0), -1)
	s.send(1, 1, words(syncID), -1)
	select {
	case res := <-started:
		if len(interfaces) == 0 {
			if !errors.Is(res.err, ErrUnavailable) {
				t.Fatalf("expected ErrUnavailable, got %v", res.err)
			}
			return nil, s
		}
		if res.err != nil {
			t.Fatal(res.err)
		}
		t.Cleanup(func() { _ = res.m.Close() })
		s.recv(registry, 0)
		bind := s.recv(registry, 0)
		iface, tail, err := readString(bind.body[4:])
		if err != nil {
			t.Fatal(err)
		}
		if want := interfaces[len(interfaces)-1]; iface != want {
			t.Fatalf("bound %q, expected %q", iface, want)
		}
		s.manager = order.Uint32(tail[4:])
		s.device = order.Uint32(s.recv(s.manager, 1).body)
		return res.m, s
	case <-ctx.Done():
		t.Fatal(ctx.Err())
	}
	return nil, nil
}

func TestClipboardCapturePersistAndClear(t *testing.T) {
	events := make(chan map[string][]byte, 4)
	m, s := startMock(t, []string{"zwlr_data_control_manager_v1", "ext_data_control_manager_v1"}, func(data map[string][]byte) { events <- data })
	id := uint32(serverIDStart)
	text := []byte("sample")
	binary := []byte{0, 255, 0, 10}
	s.offer(id, "text/plain", "image/png")
	for _, expected := range [][]byte{text, binary} {
		s.recv(id, 0)
		fd, err := s.w.takeFD()
		if err != nil {
			t.Fatal(err)
		}
		file := os.NewFile(uintptr(fd), "external-source")
		_, err = file.Write(expected)
		_ = file.Close()
		if err != nil {
			t.Fatal(err)
		}
	}
	s.barrier()
	source, offered := s.source(3)
	select {
	case data := <-events:
		if !bytes.Equal(data["text/plain"], text) || !bytes.Equal(data["image/png"], binary) {
			t.Fatalf("captured %v", data)
		}
		data["image/png"][0] = 123
	case <-time.After(time.Second):
		t.Fatal("missing clipboard callback")
	}
	s.offer(id+1, offered...)
	s.recv(id, 1)
	r, w, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	_ = r.SetReadDeadline(time.Now().Add(time.Second))
	s.send(source, 0, appendString(nil, "image/png"), int(w.Fd()))
	_ = w.Close()
	got, err := io.ReadAll(r)
	if err != nil || !bytes.Equal(got, binary) {
		t.Fatalf("served %x: %v", got, err)
	}
	snapshot := m.Snapshot()
	snapshot["image/png"][0] = 55
	if !bytes.Equal(m.Snapshot()["image/png"], binary) {
		t.Fatal("snapshot is mutable")
	}
	if types := m.Types(); !slices.Equal(types, []string{"image/png", "text/plain"}) {
		t.Fatalf("unexpected clipboard types: %v", types)
	}
	s.send(s.device, 1, words(0), -1)
	s.recv(id+1, 1)
	if len(m.Snapshot()) != 0 {
		t.Fatal("null selection replayed old data")
	}
	if types := m.Types(); types == nil || len(types) != 0 {
		t.Fatalf("expected nonnil empty clipboard types, got %#v", types)
	}
	select {
	case data := <-events:
		t.Fatalf("unexpected own or null selection callback: %v", data)
	default:
	}
	_ = s.w.conn.Close()
	<-m.done
	if m.Err() == nil {
		t.Fatal("transport loss not reported")
	}
}

func TestClipboardSupersededAndSensitive(t *testing.T) {
	events := make(chan map[string][]byte, 4)
	m, s := startMock(t, []string{"zwlr_data_control_manager_v1"}, func(data map[string][]byte) { events <- data })
	id := uint32(serverIDStart)
	s.offer(id, "text/plain")
	s.recv(id, 0)
	fd, err := s.w.takeFD()
	if err != nil {
		t.Fatal(err)
	}
	old := os.NewFile(uintptr(fd), "superseded-source")
	defer old.Close()
	s.offer(id+1, "text/plain", "x-kde-passwordManagerHint")
	s.recv(id, 1)
	s.send(s.device, 1, words(0), -1)
	s.recv(id+1, 1)
	if err := m.Copy(context.Background(), map[string][]byte{"text/plain": []byte("local")}); err != nil {
		t.Fatal(err)
	}
	source, offered := s.source(2)
	s.offer(id+2, offered...)
	s.send(s.device, 1, words(0), -1)
	s.recv(id+2, 1)
	s.send(source, 1, nil, -1)
	s.recv(source, 1)
	select {
	case data := <-events:
		t.Fatalf("unexpected stale, sensitive or own selection callback: %v", data)
	default:
	}
	if err := m.Copy(context.Background(), nil); err != nil {
		t.Fatal(err)
	}
	if got := order.Uint32(s.recv(s.device, 0).body); got != 0 {
		t.Fatalf("clear selected source %d", got)
	}
}

func TestClipboardUnavailable(t *testing.T) {
	startMock(t, nil, nil)
}

func TestClipboardSensitiveMIME(t *testing.T) {
	for _, mime := range []string{
		"x-kde-passwordManagerHint",
		"application/x-kde-passwordManagerHint",
		"X-KDE-PASSWORDMANAGERHINT",
		"APPLICATION/X-KDE-PASSWORDMANAGERHINT",
	} {
		if !IsSensitiveMIME(mime) {
			t.Errorf("did not recognize password hint %q", mime)
		}
	}
	if IsSensitiveMIME("text/plain") {
		t.Error("ordinary text format was flagged as sensitive")
	}
}

func TestClipboardClearBeforeCaptureBarrier(t *testing.T) {
	events := make(chan map[string][]byte, 1)
	m, s := startMock(t, []string{"ext_data_control_manager_v1"}, func(data map[string][]byte) { events <- data })
	id := uint32(serverIDStart)
	s.offer(id, "text/plain")
	s.recv(id, 0)
	fd, err := s.w.takeFD()
	if err != nil {
		t.Fatal(err)
	}
	file := os.NewFile(uintptr(fd), "external-source")
	_, err = file.WriteString("old")
	_ = file.Close()
	if err != nil {
		t.Fatal(err)
	}
	callback := order.Uint32(s.recv(1, 0).body)
	s.send(s.device, 1, words(0), -1)
	s.send(callback, 0, words(0), -1)
	s.send(1, 1, words(callback), -1)
	s.recv(id, 1)
	if err := m.Copy(context.Background(), nil); err != nil {
		t.Fatal(err)
	}
	if selected := order.Uint32(s.recv(s.device, 0).body); selected != 0 {
		t.Fatalf("null selection replayed old data as source %d", selected)
	}
	select {
	case data := <-events:
		t.Fatalf("unexpected callback for invalidated capture: %v", data)
	default:
	}
}

func TestClipboardWireFragment(t *testing.T) {
	m, s := startMock(t, []string{"ext_data_control_manager_v1"}, nil)
	packet := words(s.device, uint32(12)<<16|1, 0, s.device, uint32(8)<<16|2)
	for _, b := range packet {
		if _, err := s.w.conn.Write([]byte{b}); err != nil {
			t.Fatal(err)
		}
	}
	select {
	case <-m.done:
		if !errors.Is(m.Err(), ErrUnavailable) {
			t.Fatalf("unexpected terminal error: %v", m.Err())
		}
	case <-time.After(time.Second):
		t.Fatal("fragmented input did not dispatch")
	}
}

func TestClipboardWireClosesReceivedRights(t *testing.T) {
	_, s := startMock(t, []string{"ext_data_control_manager_v1"}, nil)
	r, w, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	defer w.Close()
	_ = r.SetReadDeadline(time.Now().Add(time.Second))
	s.send(s.device, 2, nil, int(w.Fd()))
	_ = w.Close()
	var b [1]byte
	if _, err := r.Read(b[:]); !errors.Is(err, io.EOF) {
		t.Fatalf("unclaimed SCM_RIGHTS fd was not closed: %v", err)
	}
}
