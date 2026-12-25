package audio

import "errors"

var (
	ErrUnsupported = errors.New("operation not supported by the available audio backends")
	ErrUnavailable = errors.New("audio backend unavailable")
	ErrPermission  = errors.New("permission denied for audio operation")
	ErrNotFound    = errors.New("audio resource not found")
)

type DeviceKind string

const (
	DeviceSink   DeviceKind = "sink"
	DeviceSource DeviceKind = "source"
)

type StreamKind string

const (
	StreamPlayback StreamKind = "playback"
	StreamRecord   StreamKind = "record"
)

type ChannelVolume struct {
	Channel string   `json:"channel"`
	Value   uint32   `json:"value"`
	Percent float64  `json:"percent"`
	DB      *float64 `json:"db,omitempty"`
}

type Port struct {
	Name        string `json:"name"`
	Description string `json:"description,omitempty"`
	Priority    uint32 `json:"priority,omitempty"`
	Available   bool   `json:"available"`
}

type Device struct {
	ID          string            `json:"id"`
	Index       uint32            `json:"index"`
	Name        string            `json:"name"`
	Description string            `json:"description,omitempty"`
	Kind        DeviceKind        `json:"kind"`
	Backend     string            `json:"backend,omitempty"`
	Default     bool              `json:"default"`
	Muted       bool              `json:"muted"`
	Volume      float64           `json:"volume"`
	Volumes     []ChannelVolume   `json:"volumes,omitempty"`
	Channels    int               `json:"channels,omitempty"`
	SampleRate  int               `json:"sample_rate,omitempty"`
	State       string            `json:"state,omitempty"`
	Driver      string            `json:"driver,omitempty"`
	Monitor     bool              `json:"monitor,omitempty"`
	CardIndex   uint32            `json:"card_index,omitempty"`
	ActivePort  string            `json:"active_port,omitempty"`
	Ports       []Port            `json:"ports,omitempty"`
	BaseVolume  float64           `json:"base_volume,omitempty"`
	Properties  map[string]string `json:"properties,omitempty"`
}

type Stream struct {
	Index          uint32            `json:"index"`
	Kind           StreamKind        `json:"kind"`
	Backend        string            `json:"backend,omitempty"`
	Name           string            `json:"name,omitempty"`
	Application    string            `json:"application,omitempty"`
	Binary         string            `json:"binary,omitempty"`
	Icon           string            `json:"icon,omitempty"`
	MediaName      string            `json:"media_name,omitempty"`
	ClientIndex    uint32            `json:"client_index,omitempty"`
	DeviceIndex    uint32            `json:"device_index,omitempty"`
	DeviceName     string            `json:"device_name,omitempty"`
	Muted          bool              `json:"muted"`
	Corked         bool              `json:"corked,omitempty"`
	HasVolume      bool              `json:"has_volume,omitempty"`
	VolumeWritable bool              `json:"volume_writable,omitempty"`
	Volume         float64           `json:"volume"`
	Volumes        []ChannelVolume   `json:"volumes,omitempty"`
	Driver         string            `json:"driver,omitempty"`
	Properties     map[string]string `json:"properties,omitempty"`
}

type Profile struct {
	Name        string `json:"name"`
	Description string `json:"description,omitempty"`
	Sinks       uint32 `json:"sinks,omitempty"`
	Sources     uint32 `json:"sources,omitempty"`
	Priority    uint32 `json:"priority,omitempty"`
	Available   bool   `json:"available"`
}

type CardPort struct {
	Name        string   `json:"name"`
	Description string   `json:"description,omitempty"`
	Direction   string   `json:"direction,omitempty"`
	Priority    uint32   `json:"priority,omitempty"`
	Available   bool     `json:"available"`
	Profiles    []string `json:"profiles,omitempty"`
}

type Card struct {
	Index         uint32            `json:"index"`
	Name          string            `json:"name"`
	Description   string            `json:"description,omitempty"`
	Backend       string            `json:"backend,omitempty"`
	Driver        string            `json:"driver,omitempty"`
	ActiveProfile string            `json:"active_profile,omitempty"`
	Profiles      []Profile         `json:"profiles,omitempty"`
	Ports         []CardPort        `json:"ports,omitempty"`
	Properties    map[string]string `json:"properties,omitempty"`
}

type ServerInfo struct {
	Name          string `json:"name"`
	Version       string `json:"version,omitempty"`
	Protocol      int    `json:"protocol,omitempty"`
	User          string `json:"user,omitempty"`
	Host          string `json:"host,omitempty"`
	DefaultSink   string `json:"default_sink,omitempty"`
	DefaultSource string `json:"default_source,omitempty"`
	IsPipeWire    bool   `json:"is_pipewire,omitempty"`
	Backend       string `json:"backend,omitempty"`
}

type Snapshot struct {
	Server  ServerInfo `json:"server"`
	Sinks   []Device   `json:"sinks,omitempty"`
	Sources []Device   `json:"sources,omitempty"`
	Streams []Stream   `json:"streams,omitempty"`
	Cards   []Card     `json:"cards,omitempty"`
}

type BackendStatus struct {
	Name           string `json:"name"`
	Available      bool   `json:"available"`
	Detail         string `json:"detail,omitempty"`
	Observer       bool   `json:"observer"`
	Watch          bool   `json:"watch"`
	DeviceControl  bool   `json:"device_control"`
	StreamControl  bool   `json:"stream_control"`
	CardControl    bool   `json:"card_control"`
	SuspendControl bool   `json:"suspend_control"`
}

type Status struct {
	State       string            `json:"state"`
	Disabled    bool              `json:"disabled"`
	Backend     string            `json:"backend,omitempty"`
	Server      *ServerInfo       `json:"server,omitempty"`
	Backends    []BackendStatus   `json:"backends"`
	Preferences map[string]string `json:"preferences,omitempty"`
}

type Capabilities struct {
	Backends    []BackendStatus   `json:"backends"`
	Effective   map[string]string `json:"effective,omitempty"`
	Preferences map[string]string `json:"preferences,omitempty"`
}

type Event struct {
	Type     string `json:"type"`
	Facility string `json:"facility,omitempty"`
	Index    uint32 `json:"index,omitempty"`
	Backend  string `json:"backend,omitempty"`
}
