// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import (
	"bufio"
	"context"
	"net"
	"sync/atomic"
	"testing"
	"time"
)

type fakeServer struct {
	conn    net.Conn
	version uint32

	infoSeen  chan struct{}
	holdFirst chan struct{}
	infoCount atomic.Int32

	masks      chan uint32
	sendEvent  bool
	ignoreZero bool
}

func (s *fakeServer) reply(cmd, tag uint32, body func(*encoder)) {
	b, err := controlFrame(cmd, tag, body)
	if err != nil {
		return
	}
	_, _ = s.conn.Write(b)
}

func (s *fakeServer) serverInfoReply(tag uint32) {
	s.reply(cmdReply, tag, func(e *encoder) {
		e.str("FakePulse")
		e.str("1.0")
		e.optStr("user")
		e.optStr("host")
		e.sampleSpec(SampleSpec{Format: FormatS16LE, Channels: 2, Rate: 44100})
		e.optStr("sink0")
		e.optStr("source0")
		e.u32(42)
	})
}

func (s *fakeServer) run() {
	r := bufio.NewReader(s.conn)
	var hdr [frameHeader]byte
	var buf []byte

	for {
		f, b, err := readFrame(r, &hdr, buf)
		buf = b
		if err != nil {
			return
		}

		d := &decoder{b: f.payload}
		cmd, tag := d.u32(), d.u32()
		if d.err != nil {
			return
		}

		switch cmd {
		case cmdAuth:
			s.reply(cmdReply, tag, func(e *encoder) { e.u32(s.version) })
		case cmdSetClientName:
			s.reply(cmdReply, tag, func(e *encoder) { e.u32(7) })
		case cmdGetServerInfo:
			n := s.infoCount.Add(1)
			select {
			case s.infoSeen <- struct{}{}:
			default:
			}
			if n == 1 && s.holdFirst != nil {
				go func() {
					<-s.holdFirst
					s.serverInfoReply(tag)
				}()
			} else {
				s.serverInfoReply(tag)
			}
		case cmdSubscribe:
			mask := d.u32()
			select {
			case s.masks <- mask:
			default:
			}
			if mask == 0 && s.ignoreZero {
				continue
			}
			s.reply(cmdReply, tag, nil)
			if mask != 0 && s.sendEvent {
				s.reply(cmdSubscribeEvent, noTag, func(e *encoder) {
					e.u32(uint32(EventChange) | uint32(FacilitySinkInput))
					e.u32(99)
				})
			}
		default:
			s.reply(cmdReply, tag, nil)
		}
	}
}

func connectFake(t *testing.T, s *fakeServer) *Client {
	t.Helper()
	clientConn, serverConn := net.Pipe()
	s.conn = serverConn
	go s.run()
	t.Cleanup(func() { _ = serverConn.Close() })

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()

	c, err := start(ctx, clientConn, address{network: "pipe", addr: "fake"}, clientConf{}, Options{Name: "test"})
	if err != nil {
		return nil
	}
	t.Cleanup(func() { _ = c.Close() })
	return c
}

func connectFakeErr(t *testing.T, s *fakeServer) error {
	t.Helper()
	clientConn, serverConn := net.Pipe()
	s.conn = serverConn
	go s.run()
	t.Cleanup(func() { _ = serverConn.Close() })

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()

	_, err := start(ctx, clientConn, address{network: "pipe", addr: "fake"}, clientConf{}, Options{Name: "test"})
	return err
}

func TestFakeHandshakeVersions(t *testing.T) {
	for _, tc := range []struct {
		version uint32
		want    int
		wantErr bool
	}{
		{13, 13, false},
		{35, 35, false},
		{99, 35, false},
		{12, 0, true},
	} {
		s := &fakeServer{version: tc.version}
		if tc.wantErr {
			if err := connectFakeErr(t, s); err == nil {
				t.Fatalf("version %d: expected error", tc.version)
			}
			continue
		}
		c := connectFake(t, s)
		if c == nil {
			t.Fatalf("version %d: connect failed", tc.version)
		}
		if c.Version() != tc.want {
			t.Fatalf("version %d: negotiated %d, want %d", tc.version, c.Version(), tc.want)
		}
	}
}

func TestFakeServerInfo(t *testing.T) {
	s := &fakeServer{version: 13}
	c := connectFake(t, s)
	if c == nil {
		t.Fatal("connect failed")
	}

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()

	info, err := c.ServerInfo(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if info.Name != "FakePulse" || info.DefaultSink != "sink0" || info.DefaultSource != "source0" || info.Cookie != 42 {
		t.Fatalf("info = %+v", info)
	}
	if info.SampleSpec.Rate != 44100 || info.SampleSpec.Channels != 2 {
		t.Fatalf("spec = %+v", info.SampleSpec)
	}
}

func TestFakeSubscribeEventAndCancelClosesChannel(t *testing.T) {
	s := &fakeServer{
		version:    35,
		masks:      make(chan uint32, 4),
		sendEvent:  true,
		ignoreZero: true,
	}
	c := connectFake(t, s)
	if c == nil {
		t.Fatal("connect failed")
	}

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	events, err := c.Subscribe(ctx, MaskSinkInput)
	if err != nil {
		t.Fatal(err)
	}

	select {
	case ev := <-events:
		if ev.Facility != FacilitySinkInput || ev.Type != EventChange || ev.Index != 99 {
			t.Fatalf("event = %+v", ev)
		}
	case <-time.After(3 * time.Second):
		t.Fatal("no event received")
	}

	cancel()

	deadline := time.After(2 * time.Second)
	for {
		select {
		case _, ok := <-events:
			if !ok {
				return
			}
		case <-deadline:
			t.Fatal("channel not closed promptly after cancel (server never acks unsubscribe)")
		}
	}
}

func TestFakeCancelledRequestKeepsConnection(t *testing.T) {
	s := &fakeServer{
		version:   13,
		infoSeen:  make(chan struct{}, 4),
		holdFirst: make(chan struct{}),
	}
	c := connectFake(t, s)
	if c == nil {
		t.Fatal("connect failed")
	}

	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	errCh := make(chan error, 1)
	go func() {
		_, err := c.ServerInfo(ctx)
		errCh <- err
	}()

	select {
	case <-s.infoSeen:
	case <-time.After(5 * time.Second):
		t.Fatal("fake server never received the info request")
	}
	cancel()

	select {
	case err := <-errCh:
		if err == nil {
			t.Fatal("cancelled request returned nil error")
		}
	case <-time.After(3 * time.Second):
		t.Fatal("cancelled request did not return")
	}

	bg, bgCancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer bgCancel()

	info, err := c.ServerInfo(bg)
	if err != nil {
		t.Fatalf("request after cancel failed (connection torn down?): %v", err)
	}
	if info.Name != "FakePulse" {
		t.Fatalf("info = %+v", info)
	}
	if err := c.Err(); err != nil {
		t.Fatalf("client error after cancel: %v", err)
	}

	close(s.holdFirst)

	info, err = c.ServerInfo(bg)
	if err != nil || info.Name != "FakePulse" {
		t.Fatalf("request after late reply = %v, %v", info, err)
	}
}
