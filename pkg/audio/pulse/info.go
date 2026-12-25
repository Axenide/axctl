// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import (
	"context"
	"time"
)

// InvalidIndex marks an absent index.
const InvalidIndex = 0xFFFFFFFF

// DeviceState is the state of a sink or source.
type DeviceState uint32

// Device states.
const (
	StateRunning   DeviceState = 0
	StateIdle      DeviceState = 1
	StateSuspended DeviceState = 2
)

// String returns the state name.
func (s DeviceState) String() string {
	switch s {
	case StateRunning:
		return "running"
	case StateIdle:
		return "idle"
	case StateSuspended:
		return "suspended"
	}

	return "invalid"
}

// Availability is whether a port or profile can be used.
type Availability uint32

// Availability values.
const (
	AvailableUnknown Availability = 0
	AvailableNo      Availability = 1
	AvailableYes     Availability = 2
)

// String returns the availability name.
func (a Availability) String() string {
	switch a {
	case AvailableNo:
		return "no"
	case AvailableYes:
		return "yes"
	}

	return "unknown"
}

// Port is a sink or source port.
type Port struct {
	Name              string
	Description       string
	Priority          uint32
	Available         Availability
	AvailabilityGroup string
	Type              uint32
}

// Sink is an output device.
type Sink struct {
	Index             uint32
	Name              string
	Description       string
	SampleSpec        SampleSpec
	ChannelMap        ChannelMap
	OwnerModule       uint32
	Volume            CVolume
	Mute              bool
	MonitorSource     uint32
	MonitorSourceName string
	Latency           time.Duration
	Driver            string
	Flags             uint32
	Properties        Proplist
	ConfiguredLatency time.Duration
	BaseVolume        Volume
	State             DeviceState
	VolumeSteps       uint32
	Card              uint32
	Ports             []Port
	ActivePort        string
	Formats           []FormatInfo
}

// Source is an input device or a sink monitor.
type Source struct {
	Index             uint32
	Name              string
	Description       string
	SampleSpec        SampleSpec
	ChannelMap        ChannelMap
	OwnerModule       uint32
	Volume            CVolume
	Mute              bool
	MonitorOf         uint32
	MonitorOfName     string
	Latency           time.Duration
	Driver            string
	Flags             uint32
	Properties        Proplist
	ConfiguredLatency time.Duration
	BaseVolume        Volume
	State             DeviceState
	VolumeSteps       uint32
	Card              uint32
	Ports             []Port
	ActivePort        string
	Formats           []FormatInfo
}

type device struct {
	index       uint32
	name, desc  string
	spec        SampleSpec
	cmap        ChannelMap
	module      uint32
	volume      CVolume
	mute        bool
	monitor     uint32
	monitorName string
	latency     time.Duration
	driver      string
	flags       uint32
	props       Proplist
	configured  time.Duration
	base        Volume
	state       DeviceState
	steps       uint32
	card        uint32
	ports       []Port
	active      string
	formats     []FormatInfo
}

func usec(d *decoder) time.Duration {
	return time.Duration(d.usec()) * time.Microsecond
}

func (c *Client) decodeDevice(d *decoder, formatsVersion int) device {
	v := device{
		index:       d.u32(),
		name:        d.optStr(),
		desc:        d.optStr(),
		spec:        d.sampleSpec(),
		cmap:        d.channelMap(),
		module:      d.u32(),
		volume:      d.cvolume(),
		mute:        d.boolean(),
		monitor:     d.u32(),
		monitorName: d.optStr(),
		latency:     usec(d),
		driver:      d.optStr(),
		flags:       d.u32(),
		state:       StateIdle,
		card:        InvalidIndex,
	}

	if c.version >= 13 {
		v.props = d.proplist()
		v.configured = usec(d)
	}

	if c.version >= 15 {
		v.base = d.volume()
		v.state = DeviceState(d.u32())
		v.steps = d.u32()
		v.card = d.u32()
	}

	if c.version >= 16 {
		n := d.u32()
		for i := uint32(0); i < n && d.err == nil; i++ {
			p := Port{Name: d.optStr(), Description: d.optStr(), Priority: d.u32()}

			if c.version >= 24 {
				p.Available = Availability(d.u32())
			}

			if c.version >= 34 {
				p.AvailabilityGroup = d.optStr()
				p.Type = d.u32()
			}

			v.ports = append(v.ports, p)
		}

		v.active = d.optStr()
	}

	if c.version >= formatsVersion {
		v.formats = decodeFormats(d)
	}

	return v
}

func decodeFormats(d *decoder) []FormatInfo {
	n := int(d.u8())

	var out []FormatInfo
	for i := 0; i < n && d.err == nil; i++ {
		out = append(out, d.formatInfo())
	}

	return out
}

func (c *Client) decodeSink(d *decoder) Sink {
	v := c.decodeDevice(d, 21)

	return Sink{v.index, v.name, v.desc, v.spec, v.cmap, v.module, v.volume, v.mute, v.monitor, v.monitorName,
		v.latency, v.driver, v.flags, v.props, v.configured, v.base, v.state, v.steps, v.card, v.ports, v.active, v.formats}
}

func (c *Client) decodeSource(d *decoder) Source {
	v := c.decodeDevice(d, 22)

	return Source{v.index, v.name, v.desc, v.spec, v.cmap, v.module, v.volume, v.mute, v.monitor, v.monitorName,
		v.latency, v.driver, v.flags, v.props, v.configured, v.base, v.state, v.steps, v.card, v.ports, v.active, v.formats}
}

// SinkInput is a playback stream.
type SinkInput struct {
	Index          uint32
	Name           string
	OwnerModule    uint32
	Client         uint32
	Sink           uint32
	SampleSpec     SampleSpec
	ChannelMap     ChannelMap
	Volume         CVolume
	BufferLatency  time.Duration
	SinkLatency    time.Duration
	ResampleMethod string
	Driver         string
	Mute           bool
	Properties     Proplist
	Corked         bool
	HasVolume      bool
	VolumeWritable bool
	Format         FormatInfo
}

func (c *Client) decodeSinkInput(d *decoder) SinkInput {
	v := SinkInput{
		Index:          d.u32(),
		Name:           d.optStr(),
		OwnerModule:    d.u32(),
		Client:         d.u32(),
		Sink:           d.u32(),
		SampleSpec:     d.sampleSpec(),
		ChannelMap:     d.channelMap(),
		Volume:         d.cvolume(),
		BufferLatency:  usec(d),
		SinkLatency:    usec(d),
		ResampleMethod: d.optStr(),
		Driver:         d.optStr(),
		HasVolume:      true,
		VolumeWritable: true,
	}

	v.Mute = d.boolean()
	v.Properties = d.proplist()

	if c.version >= 19 {
		v.Corked = d.boolean()
	}

	if c.version >= 20 {
		v.HasVolume = d.boolean()
		v.VolumeWritable = d.boolean()
	}

	if c.version >= 21 {
		v.Format = d.formatInfo()
	}

	return v
}

// SourceOutput is a record stream.
type SourceOutput struct {
	Index          uint32
	Name           string
	OwnerModule    uint32
	Client         uint32
	Source         uint32
	SampleSpec     SampleSpec
	ChannelMap     ChannelMap
	BufferLatency  time.Duration
	SourceLatency  time.Duration
	ResampleMethod string
	Driver         string
	Properties     Proplist
	Corked         bool
	Volume         CVolume
	Mute           bool
	HasVolume      bool
	VolumeWritable bool
	Format         FormatInfo
}

func (c *Client) decodeSourceOutput(d *decoder) SourceOutput {
	v := SourceOutput{
		Index:          d.u32(),
		Name:           d.optStr(),
		OwnerModule:    d.u32(),
		Client:         d.u32(),
		Source:         d.u32(),
		SampleSpec:     d.sampleSpec(),
		ChannelMap:     d.channelMap(),
		BufferLatency:  usec(d),
		SourceLatency:  usec(d),
		ResampleMethod: d.optStr(),
		Driver:         d.optStr(),
	}

	v.Properties = d.proplist()

	if c.version >= 19 {
		v.Corked = d.boolean()
	}

	if c.version >= 22 {
		v.Volume = d.cvolume()
		v.Mute = d.boolean()
		v.HasVolume = d.boolean()
		v.VolumeWritable = d.boolean()
		v.Format = d.formatInfo()
	}

	return v
}

// Profile is a card profile.
type Profile struct {
	Name        string
	Description string
	Sinks       uint32
	Sources     uint32
	Priority    uint32
	Available   bool
}

// Direction is the direction of a card port.
type Direction uint8

// Port directions.
const (
	DirectionOutput Direction = 1
	DirectionInput  Direction = 2
)

// CardPort is a port of a card.
type CardPort struct {
	Name              string
	Description       string
	Priority          uint32
	Available         Availability
	Direction         Direction
	Properties        Proplist
	Profiles          []string
	LatencyOffset     time.Duration
	AvailabilityGroup string
	Type              uint32
}

// Card is a sound card.
type Card struct {
	Index         uint32
	Name          string
	OwnerModule   uint32
	Driver        string
	Profiles      []Profile
	ActiveProfile string
	Properties    Proplist
	Ports         []CardPort
}

func (c *Client) decodeCard(d *decoder) Card {
	v := Card{Index: d.u32(), Name: d.optStr(), OwnerModule: d.u32(), Driver: d.optStr()}

	n := d.u32()
	for i := uint32(0); i < n && d.err == nil; i++ {
		p := Profile{Name: d.optStr(), Description: d.optStr(), Sinks: d.u32(), Sources: d.u32(), Priority: d.u32(), Available: true}

		if c.version >= 29 {
			p.Available = d.u32() != 0
		}

		v.Profiles = append(v.Profiles, p)
	}

	v.ActiveProfile = d.optStr()
	v.Properties = d.proplist()

	if c.version < 26 {
		return v
	}

	n = d.u32()
	for i := uint32(0); i < n && d.err == nil; i++ {
		p := CardPort{
			Name:        d.optStr(),
			Description: d.optStr(),
			Priority:    d.u32(),
			Available:   Availability(d.u32()),
			Direction:   Direction(d.u8()),
			Properties:  d.proplist(),
		}

		m := d.u32()
		for j := uint32(0); j < m && d.err == nil; j++ {
			p.Profiles = append(p.Profiles, d.optStr())
		}

		if c.version >= 27 {
			p.LatencyOffset = time.Duration(d.s64()) * time.Microsecond
		}

		if c.version >= 34 {
			p.AvailabilityGroup = d.optStr()
			p.Type = d.u32()
		}

		v.Ports = append(v.Ports, p)
	}

	return v
}

func list[T any](ctx context.Context, c *Client, cmd uint32, decode func(*decoder) T) ([]T, error) {
	d, err := c.request(ctx, cmd, nil)
	if err != nil {
		return nil, err
	}

	var out []T
	for len(d.b) > 0 && d.err == nil {
		out = append(out, decode(d))
	}

	return out, d.finish()
}

func one[T any](ctx context.Context, c *Client, cmd, index uint32, name string, named bool, decode func(*decoder) T) (*T, error) {
	d, err := c.request(ctx, cmd, func(e *encoder) {
		e.u32(index)

		if named {
			e.optStr(name)
		}
	})
	if err != nil {
		return nil, err
	}

	v := decode(d)
	if err := d.finish(); err != nil {
		return nil, err
	}

	return &v, nil
}

// Sinks lists the sinks.
func (c *Client) Sinks(ctx context.Context) ([]Sink, error) {
	return list(ctx, c, cmdGetSinkInfoList, c.decodeSink)
}

// Sink returns the sink with the given name, "@DEFAULT_SINK@" for the default.
func (c *Client) Sink(ctx context.Context, name string) (*Sink, error) {
	return one(ctx, c, cmdGetSinkInfo, InvalidIndex, name, true, c.decodeSink)
}

// SinkByIndex returns the sink with the given index.
func (c *Client) SinkByIndex(ctx context.Context, index uint32) (*Sink, error) {
	return one(ctx, c, cmdGetSinkInfo, index, "", true, c.decodeSink)
}

// Sources lists the sources, monitors included.
func (c *Client) Sources(ctx context.Context) ([]Source, error) {
	return list(ctx, c, cmdGetSourceInfoList, c.decodeSource)
}

// Source returns the source with the given name, "@DEFAULT_SOURCE@" for the default.
func (c *Client) Source(ctx context.Context, name string) (*Source, error) {
	return one(ctx, c, cmdGetSourceInfo, InvalidIndex, name, true, c.decodeSource)
}

// SourceByIndex returns the source with the given index.
func (c *Client) SourceByIndex(ctx context.Context, index uint32) (*Source, error) {
	return one(ctx, c, cmdGetSourceInfo, index, "", true, c.decodeSource)
}

// SinkInputs lists the playback streams.
func (c *Client) SinkInputs(ctx context.Context) ([]SinkInput, error) {
	return list(ctx, c, cmdGetSinkInputInfoList, c.decodeSinkInput)
}

// SinkInput returns the playback stream with the given index.
func (c *Client) SinkInput(ctx context.Context, index uint32) (*SinkInput, error) {
	return one(ctx, c, cmdGetSinkInputInfo, index, "", false, c.decodeSinkInput)
}

// SourceOutputs lists the record streams.
func (c *Client) SourceOutputs(ctx context.Context) ([]SourceOutput, error) {
	return list(ctx, c, cmdGetSourceOutputInfoList, c.decodeSourceOutput)
}

// SourceOutput returns the record stream with the given index.
func (c *Client) SourceOutput(ctx context.Context, index uint32) (*SourceOutput, error) {
	return one(ctx, c, cmdGetSourceOutputInfo, index, "", false, c.decodeSourceOutput)
}

// Cards lists the sound cards.
func (c *Client) Cards(ctx context.Context) ([]Card, error) {
	if err := c.need(15); err != nil {
		return nil, err
	}

	return list(ctx, c, cmdGetCardInfoList, c.decodeCard)
}

// Card returns the card with the given name.
func (c *Client) Card(ctx context.Context, name string) (*Card, error) {
	if err := c.need(15); err != nil {
		return nil, err
	}

	return one(ctx, c, cmdGetCardInfo, InvalidIndex, name, true, c.decodeCard)
}

// CardByIndex returns the card with the given index.
func (c *Client) CardByIndex(ctx context.Context, index uint32) (*Card, error) {
	if err := c.need(15); err != nil {
		return nil, err
	}

	return one(ctx, c, cmdGetCardInfo, index, "", true, c.decodeCard)
}
