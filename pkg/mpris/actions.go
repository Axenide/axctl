package mpris

import (
	"errors"
	"fmt"
	"math"
	"net/url"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/godbus/dbus/v5"
)

func (p endpoint) execute(action string, value *string, key string) (any, error) {
	switch action {
	case "Metadata":
		return p.metadata(key)
	case "Status":
		return property[string](p, "PlaybackStatus")
	case "Play", "Pause", "PlayPause", "Stop", "Next", "Previous":
		return p.transport(action)
	case "Position":
		return p.position(value)
	case "Volume":
		return p.volume(value)
	case "Loop":
		return p.loop(value)
	case "Shuffle":
		return p.shuffle(value)
	case "Open":
		if value == nil {
			return nil, errors.New("MPRIS Open requires a URI or absolute file path")
		}
		uri, err := mediaURI(*value)
		if err != nil {
			return nil, err
		}
		if err := p.require("CanControl"); err != nil {
			return nil, err
		}
		return p.mutate(playerIface+".OpenUri", uri)
	default:
		return nil, fmt.Errorf("unknown MPRIS action %q", action)
	}
}

func (p endpoint) transport(action string) (any, error) {
	if err := p.require("CanControl"); err != nil {
		return nil, err
	}
	capability := ""
	switch action {
	case "Play":
		capability = "CanPlay"
	case "Pause":
		capability = "CanPause"
	case "Next":
		capability = "CanGoNext"
	case "Previous":
		capability = "CanGoPrevious"
	case "PlayPause":
		status, err := property[string](p, "PlaybackStatus")
		if err != nil {
			return nil, err
		}
		capability = "CanPlay"
		if status == "Playing" {
			capability = "CanPause"
		}
	}
	if capability != "" {
		if err := p.require(capability); err != nil {
			return nil, err
		}
	}
	return p.mutate(playerIface + "." + action)
}

func parseAmount(value string) (amount float64, relative bool, err error) {
	input := strings.TrimSpace(value)
	if unsigned, ok := strings.CutSuffix(input, "+"); ok {
		input, relative = unsigned, true
	} else if unsigned, ok := strings.CutSuffix(input, "-"); ok {
		input, relative = unsigned, true
	}
	amount, err = strconv.ParseFloat(input, 64)
	if err != nil || math.IsNaN(amount) || math.IsInf(amount, 0) || amount < 0 {
		return 0, false, fmt.Errorf("invalid MPRIS amount %q: expected a nonnegative number with an optional trailing + or -", value)
	}
	if relative && strings.HasSuffix(strings.TrimSpace(value), "-") {
		amount = -amount
	}
	return amount, relative, nil
}

func (p endpoint) position(value *string) (any, error) {
	if value == nil {
		position, err := property[int64](p, "Position")
		return float64(position) / 1e6, err
	}
	seconds, relative, err := parseAmount(*value)
	if err != nil {
		return nil, err
	}
	microseconds := math.Round(seconds * 1e6)
	if microseconds >= -float64(math.MinInt64) || microseconds < float64(math.MinInt64) {
		return nil, fmt.Errorf("MPRIS position out of range: %q", *value)
	}
	if err := p.require("CanControl", "CanSeek"); err != nil {
		return nil, err
	}
	if relative {
		return p.mutate(playerIface+".Seek", int64(microseconds))
	}
	metadata, err := property[map[string]dbus.Variant](p, "Metadata")
	if err != nil {
		return nil, err
	}
	var id dbus.ObjectPath
	switch value := metadata["mpris:trackid"].Value().(type) {
	case dbus.ObjectPath:
		id = value
	case string:
		id = dbus.ObjectPath(value)
	}
	if !id.IsValid() || id == "/org/mpris/MediaPlayer2/TrackList/NoTrack" {
		return nil, fmt.Errorf("%w: no valid current track ID", ErrUnsupported)
	}
	return p.mutate(playerIface+".SetPosition", id, int64(microseconds))
}

func (p endpoint) volume(value *string) (any, error) {
	if value == nil {
		return p.getVolume()
	}
	amount, relative, err := parseAmount(*value)
	if err != nil {
		return nil, err
	}
	if err := p.require("CanControl"); err != nil {
		return nil, err
	}
	if relative {
		current, err := p.getVolume()
		if err != nil {
			return nil, err
		}
		amount = math.Max(0, current+amount)
	}
	if math.IsNaN(amount) || math.IsInf(amount, 0) {
		return nil, errors.New("MPRIS volume is not finite")
	}
	return p.set("Volume", amount)
}

func (p endpoint) getVolume() (float64, error) {
	volume, err := property[float64](p, "Volume")
	if err != nil {
		return 0, err
	}
	if math.IsNaN(volume) || math.IsInf(volume, 0) {
		return 0, errors.New("MPRIS volume is not finite")
	}
	return volume, nil
}

func (p endpoint) loop(value *string) (any, error) {
	if value == nil {
		return property[string](p, "LoopStatus")
	}
	var status string
	switch strings.ToLower(strings.TrimSpace(*value)) {
	case "none":
		status = "None"
	case "track":
		status = "Track"
	case "playlist":
		status = "Playlist"
	default:
		return nil, fmt.Errorf("invalid MPRIS loop status %q: expected None, Track or Playlist", *value)
	}
	if err := p.require("CanControl"); err != nil {
		return nil, err
	}
	return p.set("LoopStatus", status)
}

func (p endpoint) shuffle(value *string) (any, error) {
	if value == nil {
		return property[bool](p, "Shuffle")
	}
	if err := p.require("CanControl"); err != nil {
		return nil, err
	}
	var enabled bool
	switch strings.ToLower(strings.TrimSpace(*value)) {
	case "on":
		enabled = true
	case "off":
		enabled = false
	case "toggle":
		current, err := property[bool](p, "Shuffle")
		if err != nil {
			return nil, err
		}
		enabled = !current
	default:
		return nil, fmt.Errorf("invalid MPRIS shuffle value %q: expected On, Off or Toggle", *value)
	}
	return p.set("Shuffle", enabled)
}

func mediaURI(input string) (string, error) {
	if filepath.IsAbs(input) {
		return (&url.URL{Scheme: "file", Path: input}).String(), nil
	}
	uri, err := url.Parse(input)
	if err != nil || uri.Scheme == "" || (strings.EqualFold(uri.Scheme, "file") && !filepath.IsAbs(uri.Path)) {
		return "", fmt.Errorf("invalid MPRIS URI or absolute file path %q", input)
	}
	return uri.String(), nil
}
