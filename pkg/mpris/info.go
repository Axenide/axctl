package mpris

import (
	"errors"

	"github.com/godbus/dbus/v5"
)

type PlayerInfo struct {
	Player        string  `json:"player"`
	Identity      *string `json:"identity,omitempty"`
	DesktopEntry  *string `json:"desktopEntry,omitempty"`
	CanControl    *bool   `json:"canControl,omitempty"`
	CanPlay       *bool   `json:"canPlay,omitempty"`
	CanPause      *bool   `json:"canPause,omitempty"`
	CanGoNext     *bool   `json:"canGoNext,omitempty"`
	CanGoPrevious *bool   `json:"canGoPrevious,omitempty"`
	CanSeek       *bool   `json:"canSeek,omitempty"`
}

func (p endpoint) info(player string) (any, error) {
	root, err := p.infoProperties(rootIface)
	if err != nil {
		return nil, err
	}
	capabilities, err := p.infoProperties(playerIface)
	if err != nil {
		return nil, err
	}
	return PlayerInfo{
		Player:        player,
		Identity:      optionalProperty[string](root, "Identity"),
		DesktopEntry:  optionalProperty[string](root, "DesktopEntry"),
		CanControl:    optionalProperty[bool](capabilities, "CanControl"),
		CanPlay:       optionalProperty[bool](capabilities, "CanPlay"),
		CanPause:      optionalProperty[bool](capabilities, "CanPause"),
		CanGoNext:     optionalProperty[bool](capabilities, "CanGoNext"),
		CanGoPrevious: optionalProperty[bool](capabilities, "CanGoPrevious"),
		CanSeek:       optionalProperty[bool](capabilities, "CanSeek"),
	}, nil
}

func (p endpoint) infoProperties(iface string) (map[string]dbus.Variant, error) {
	var values map[string]dbus.Variant
	err := p.call(properties+".GetAll", iface).Store(&values)
	if errors.Is(err, ErrUnsupported) {
		return nil, nil
	}
	return values, err
}

func optionalProperty[T any](values map[string]dbus.Variant, name string) *T {
	if value, ok := values[name].Value().(T); ok {
		return &value
	}
	return nil
}
