// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"net"
	"os"
	"os/user"
	"path/filepath"
	"strconv"
	"sync"
	"syscall"
	"time"
)

const (
	protocolVersion = 35
	minVersion      = 13
	versionMask     = 0xFFFF
)

// Options configures a connection.
type Options struct {
	// Server is a server list in PULSE_SERVER syntax; empty means PulseAudio's discovery.
	Server string
	// Name is the application name shown by the server.
	Name string
	// Properties are added to the client's property list.
	Properties Proplist
}

type response struct {
	cmd     uint32
	payload []byte
}

// Client is a connection to a PulseAudio server. Concurrent requests from
// multiple goroutines are safe; a request whose context is cancelled before
// its frame is written never touches the connection.
type Client struct {
	conn net.Conn
	addr address
	conf clientConf

	wsem chan struct{}

	mu      sync.Mutex
	tag     uint32
	pending map[uint32]chan response

	subMu sync.Mutex
	sub   *subscription
	mask  Mask

	version int
	index   uint32

	done      chan struct{}
	closeOnce sync.Once
	err       error
}

// Connect connects to the first reachable server and authenticates. It only
// falls through to the next server on transport errors; authentication and
// protocol errors are reported immediately.
func Connect(ctx context.Context, o Options) (*Client, error) {
	addrs, conf := servers(o.Server)
	if len(addrs) == 0 {
		return nil, errors.New("pulse: no server address")
	}

	var errs []error

	for _, a := range addrs {
		c, err := dial(ctx, a, conf, o)
		if err == nil {
			return c, nil
		}

		errs = append(errs, fmt.Errorf("%s %s: %w", a.network, a.addr, err))

		if ctx.Err() != nil || fatalConnectErr(err) {
			break
		}
	}

	return nil, fmt.Errorf("pulse: connect: %w", errors.Join(errs...))
}

func fatalConnectErr(err error) bool {
	var perr Error
	if errors.As(err, &perr) {
		return true
	}
	return errors.Is(err, ErrProtocol)
}

func dial(ctx context.Context, a address, conf clientConf, o Options) (*Client, error) {
	var d net.Dialer

	for wait := time.Millisecond; ; wait = min(2*wait, 100*time.Millisecond) {
		conn, err := d.DialContext(ctx, a.network, a.addr)
		if err == nil {
			return start(ctx, conn, a, conf, o)
		}

		if !errors.Is(err, syscall.EAGAIN) {
			return nil, err
		}

		select {
		case <-ctx.Done():
			return nil, err
		case <-time.After(wait):
		}
	}
}

func start(ctx context.Context, conn net.Conn, a address, conf clientConf, o Options) (*Client, error) {
	c := &Client{
		conn:    conn,
		addr:    a,
		conf:    conf,
		wsem:    make(chan struct{}, 1),
		pending: map[uint32]chan response{},
		done:    make(chan struct{}),
	}

	go c.read()

	if err := c.handshake(ctx, o); err != nil {
		c.fail(err)

		return nil, err
	}

	return c, nil
}

func (c *Client) handshake(ctx context.Context, o Options) error {
	cookie := loadCookie(c.conf)

	d, err := c.roundTrip(ctx, cmdAuth, func(e *encoder) {
		e.u32(protocolVersion)
		e.arbitrary(cookie)
	}, func(b []byte) error { return writeWithCredentials(c.conn, b) })
	if err != nil {
		return err
	}

	v := int(d.u32() & versionMask)
	if err := d.finish(); err != nil {
		return err
	}

	if v < minVersion {
		return fmt.Errorf("pulse: server protocol version %d, need %d", v, minVersion)
	}

	c.version = min(v, protocolVersion)

	props := clientProperties(o)

	d, err = c.request(ctx, cmdSetClientName, func(e *encoder) { e.proplist(props) })
	if err != nil {
		return err
	}

	c.index = d.u32()
	if c.index == noTag {
		return fmt.Errorf("%w: server assigned invalid client index", ErrProtocol)
	}

	return d.finish()
}

func clientProperties(o Options) Proplist {
	p := Proplist{}

	name := o.Name
	if name == "" {
		name = filepath.Base(os.Args[0])
	}

	p["application.name"] = name
	p["application.process.id"] = strconv.Itoa(os.Getpid())
	p["application.process.binary"] = filepath.Base(os.Args[0])
	p["application.process.machine_id"] = machineID()

	if h, err := os.Hostname(); err == nil {
		p["application.process.host"] = h
	}

	if u, err := user.Current(); err == nil {
		p["application.process.user"] = u.Username
	}

	if l := os.Getenv("LANG"); l != "" {
		p["application.language"] = l
	}

	for k, v := range o.Properties {
		p[k] = v
	}

	return p
}

// Version is the negotiated protocol version.
func (c *Client) Version() int { return c.version }

// Index is the server's index of this client.
func (c *Client) Index() uint32 { return c.index }

// Server is the address of the connected server.
func (c *Client) Server() string { return c.addr.network + ":" + c.addr.addr }

// Close closes the connection; pending requests fail with ErrClosed.
func (c *Client) Close() error {
	c.fail(ErrClosed)

	return nil
}

// Done is closed when the connection ends.
func (c *Client) Done() <-chan struct{} { return c.done }

// Err returns the error that ended the connection.
func (c *Client) Err() error {
	select {
	case <-c.done:
		return c.err
	default:
		return nil
	}
}

func (c *Client) fail(err error) {
	c.closeOnce.Do(func() {
		c.mu.Lock()
		c.err = err
		c.pending = map[uint32]chan response{}
		c.mu.Unlock()

		close(c.done)

		_ = c.conn.Close()

		c.subMu.Lock()
		sub := c.sub
		c.subMu.Unlock()
		if sub != nil {
			sub.close()
		}
	})
}

func (c *Client) register() (uint32, chan response) {
	c.mu.Lock()
	defer c.mu.Unlock()

	for {
		c.tag++
		if c.tag == noTag {
			c.tag = 0
		}
		if _, taken := c.pending[c.tag]; !taken {
			break
		}
	}

	ch := make(chan response, 1)
	c.pending[c.tag] = ch

	return c.tag, ch
}

func (c *Client) unregister(tag uint32) {
	c.mu.Lock()
	delete(c.pending, tag)
	c.mu.Unlock()
}

// write sends one frame, honouring context cancellation while waiting for
// the write lock and before any byte is written. The boolean reports whether
// bytes may have been written (only then may the caller fail the connection).
func (c *Client) write(ctx context.Context, b []byte, w func([]byte) error) (bool, error) {
	select {
	case c.wsem <- struct{}{}:
	case <-ctx.Done():
		return false, ctx.Err()
	case <-c.done:
		return false, c.err
	}
	defer func() { <-c.wsem }()

	if err := ctx.Err(); err != nil {
		return false, err
	}

	select {
	case <-c.done:
		return false, c.err
	default:
	}

	if dl, ok := ctx.Deadline(); ok {
		_ = c.conn.SetWriteDeadline(dl)
		defer c.conn.SetWriteDeadline(time.Time{})
	}

	if w == nil {
		_, err := c.conn.Write(b)

		return true, err
	}

	return true, w(b)
}

func (c *Client) request(ctx context.Context, cmd uint32, body func(*encoder)) (*decoder, error) {
	return c.roundTrip(ctx, cmd, body, nil)
}

func (c *Client) roundTrip(ctx context.Context, cmd uint32, body func(*encoder), w func([]byte) error) (*decoder, error) {
	tag, ch, err := c.send(ctx, cmd, body, w)
	if err != nil {
		return nil, err
	}

	select {
	case r := <-ch:
		return reply(r)
	case <-ctx.Done():
		c.unregister(tag)

		return nil, ctx.Err()
	case <-c.done:
		return nil, c.err
	}
}

func (c *Client) send(ctx context.Context, cmd uint32, body func(*encoder), w func([]byte) error) (uint32, chan response, error) {
	select {
	case <-c.done:
		return 0, nil, c.err
	default:
	}

	if err := ctx.Err(); err != nil {
		return 0, nil, err
	}

	tag, ch := c.register()

	b, err := controlFrame(cmd, tag, body)
	if err != nil {
		c.unregister(tag)

		return 0, nil, err
	}

	wrote, err := c.write(ctx, b, w)
	if err != nil {
		c.unregister(tag)

		if !wrote {
			return 0, nil, err
		}

		c.fail(fmt.Errorf("%w: %w", ErrDisconnected, err))

		return 0, nil, c.err
	}

	return tag, ch, nil
}

func reply(r response) (*decoder, error) {
	d := &decoder{b: r.payload}

	switch r.cmd {
	case cmdReply:
		return d, nil
	case cmdError:
		code := d.u32()
		if err := d.finish(); err != nil {
			return nil, err
		}

		return nil, Error(code)
	}

	return nil, fmt.Errorf("%w: reply command %d", ErrProtocol, r.cmd)
}

func (c *Client) ack(ctx context.Context, cmd uint32, body func(*encoder)) error {
	d, err := c.request(ctx, cmd, body)
	if err != nil {
		return err
	}

	return d.finish()
}

func (c *Client) read() {
	r := bufio.NewReaderSize(c.conn, 64<<10)

	var (
		hdr [frameHeader]byte
		buf []byte
	)

	for {
		f, b, err := readFrame(r, &hdr, buf)
		buf = b

		if err != nil {
			if !errors.Is(err, ErrProtocol) {
				err = fmt.Errorf("%w: %w", ErrDisconnected, err)
			}

			c.fail(err)

			return
		}

		if f.channel != controlChannel {
			continue
		}

		d := decoder{b: f.payload}
		cmd, tag := d.u32(), d.u32()

		if d.err != nil {
			c.fail(d.err)

			return
		}

		if cmd == cmdReply || cmd == cmdError {
			c.mu.Lock()
			ch, ok := c.pending[tag]
			delete(c.pending, tag)
			c.mu.Unlock()

			if ok {
				ch <- response{cmd: cmd, payload: append([]byte(nil), d.b...)}
			}

			continue
		}

		if cmd == cmdSubscribeEvent {
			if err := c.onSubscribeEvent(&decoder{b: d.b}); err != nil {
				c.fail(err)

				return
			}

			continue
		}
	}
}
