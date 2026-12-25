// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import (
	"context"
	"strconv"
	"sync"
	"time"
)

// Facility is the kind of object an event is about.
type Facility uint32

// Event facilities.
const (
	FacilitySink         Facility = 0
	FacilitySource       Facility = 1
	FacilitySinkInput    Facility = 2
	FacilitySourceOutput Facility = 3
	FacilityModule       Facility = 4
	FacilityClient       Facility = 5
	FacilitySampleCache  Facility = 6
	FacilityServer       Facility = 7
	FacilityCard         Facility = 9
)

var facilityNames = [...]string{"sink", "source", "sink-input", "source-output", "module", "client", "sample-cache", "server", "", "card"}

// String returns the facility name.
func (f Facility) String() string {
	if int(f) < len(facilityNames) && facilityNames[f] != "" {
		return facilityNames[f]
	}

	return "facility " + strconv.Itoa(int(f))
}

// EventType tells whether an object appeared, changed or was removed.
type EventType uint32

// Event types.
const (
	EventNew    EventType = 0x00
	EventChange EventType = 0x10
	EventRemove EventType = 0x20
)

// String returns the event type name.
func (t EventType) String() string {
	switch t {
	case EventNew:
		return "new"
	case EventChange:
		return "change"
	case EventRemove:
		return "remove"
	}

	return "type " + strconv.Itoa(int(t))
}

// Mask selects the facilities a subscription receives.
type Mask uint32

// Subscription masks.
const (
	MaskSink         Mask = 1 << FacilitySink
	MaskSource       Mask = 1 << FacilitySource
	MaskSinkInput    Mask = 1 << FacilitySinkInput
	MaskSourceOutput Mask = 1 << FacilitySourceOutput
	MaskModule       Mask = 1 << FacilityModule
	MaskClient       Mask = 1 << FacilityClient
	MaskSampleCache  Mask = 1 << FacilitySampleCache
	MaskServer       Mask = 1 << FacilityServer
	MaskCard         Mask = 1 << FacilityCard
	MaskAll               = MaskSink | MaskSource | MaskSinkInput | MaskSourceOutput | MaskModule | MaskClient | MaskSampleCache | MaskServer | MaskCard
)

const (
	facilityMask  = 0x0F
	eventTypeMask = 0x30
)

// Event is a change notification from the server.
type Event struct {
	Facility Facility
	Type     EventType
	Index    uint32
}

const subscriptionBuffer = 64

// subscription is the single active subscriber. Events are refresh hints,
// so delivery is bounded and non-blocking: when the buffer is full the
// event is dropped instead of growing memory without bound.
type subscription struct {
	mask   Mask
	ch     chan Event
	done   chan struct{}
	mu     sync.Mutex
	closed bool
}

func (s *subscription) push(e Event) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.closed {
		return
	}

	select {
	case s.ch <- e:
	default:
	}
}

func (s *subscription) close() {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.closed {
		return
	}

	s.closed = true
	close(s.ch)
	close(s.done)
}

func (c *Client) onSubscribeEvent(d *decoder) error {
	ev, index := d.u32(), d.u32()
	if err := d.finish(); err != nil {
		return err
	}

	e := Event{Facility: Facility(ev & facilityMask), Type: EventType(ev & eventTypeMask), Index: index}

	c.subMu.Lock()
	sub, mask := c.sub, c.mask
	c.subMu.Unlock()

	if sub != nil && mask&(1<<e.Facility) != 0 {
		sub.push(e)
	}

	return nil
}

// Subscribe delivers the server's events for mask until ctx ends or the
// connection closes. Only one subscription is active per connection;
// subscribing again replaces the previous one, whose channel is closed.
func (c *Client) Subscribe(ctx context.Context, mask Mask) (<-chan Event, error) {
	if mask == 0 || mask&^MaskAll != 0 {
		return nil, ErrInvalid
	}

	s := &subscription{mask: mask, ch: make(chan Event, subscriptionBuffer), done: make(chan struct{})}

	c.subMu.Lock()
	prev := c.sub
	c.sub = s
	c.mask = mask
	c.subMu.Unlock()

	if err := c.ack(ctx, cmdSubscribe, func(e *encoder) { e.u32(uint32(mask)) }); err != nil {
		c.clearSubscription(s)
		s.close()
		if prev != nil {
			prev.close()
		}

		return nil, err
	}

	if prev != nil {
		prev.close()
	}

	go c.watchSubscription(ctx, s)

	return s.ch, nil
}

func (c *Client) clearSubscription(s *subscription) {
	c.subMu.Lock()
	if c.sub == s {
		c.sub = nil
		c.mask = 0
	}
	c.subMu.Unlock()
}

func (c *Client) watchSubscription(ctx context.Context, s *subscription) {
	select {
	case <-s.done:
		return
	case <-c.done:
		s.close()
		return
	case <-ctx.Done():
	}

	s.close()
	c.clearSubscription(s)

	select {
	case <-c.done:
		return
	default:
	}

	// Best-effort unsubscribe with a bounded wait, serialized against new
	// subscriptions. The subscriber channel is already closed above, so a
	// stalled server can never leave the consumer blocked.
	c.subMu.Lock()
	defer c.subMu.Unlock()

	if c.sub != nil {
		return
	}

	mctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 3*time.Second)
	defer cancel()

	if err := c.ack(mctx, cmdSubscribe, func(e *encoder) { e.u32(0) }); err == nil {
		c.mask = 0
	}
}
