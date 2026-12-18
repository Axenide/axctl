package server

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"axctl/pkg/mpris"
)

type mediaPlayerClient interface {
	List(context.Context) ([]string, error)
	Execute(ctx context.Context, player, action string, value *string, key string) (any, error)
	Watch(context.Context) (<-chan mpris.Event, error)
	Close() error
}

func (s *Server) startMediaEvents() {
	if s.media == nil {
		return
	}
	events, err := s.media.Watch(s.servicesCtx)
	if err != nil {
		fmt.Printf("Warning: Failed to watch MPRIS players: %v\n", err)
		return
	}
	go func() {
		for {
			select {
			case <-s.servicesCtx.Done():
				return
			case event, ok := <-events:
				if !ok {
					return
				}
				switch event.Kind {
				case "added":
					s.broadcastStandaloneEvent("Event.MediaPlayerAdded", event)
				case "removed":
					s.broadcastStandaloneEvent("Event.MediaPlayerRemoved", event)
				case "changed":
					s.broadcastStandaloneEvent("Event.MediaPlayerChanged", event)
				case "seeked":
					s.broadcastStandaloneEvent("Event.MediaSeeked", event)
				}
			}
		}
	}()
}

type mediaParams struct {
	Player string  `json:"player"`
	All    bool    `json:"all"`
	Value  *string `json:"value"`
	Key    string  `json:"key"`
}

type mediaPlayerResult struct {
	Player string `json:"player"`
	Result any    `json:"result,omitempty"`
	Error  string `json:"error,omitempty"`
}

func (s *Server) handleMedia(action string, raw json.RawMessage) (any, error) {
	var p mediaParams
	if len(raw) > 0 {
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %w", err)
		}
	}
	if p.Key != "" && action != "Metadata" {
		return nil, fmt.Errorf("key is only supported by Media.Metadata")
	}
	switch action {
	case "Open":
		if p.Value == nil || *p.Value == "" {
			return nil, fmt.Errorf("Media.Open requires a URI or absolute file path")
		}
	case "Position", "Volume", "Loop", "Shuffle":
	default:
		if p.Value != nil {
			return nil, fmt.Errorf("Media.%s does not accept a value", action)
		}
	}
	if action == "List" && (p.Player != "" || p.All) {
		return nil, fmt.Errorf("Media.List does not take a player selection")
	}
	if s.media == nil {
		if s.mediaErr != nil {
			return nil, fmt.Errorf("MPRIS session bus unavailable: %w", s.mediaErr)
		}
		return nil, fmt.Errorf("MPRIS session bus unavailable")
	}

	ctx, cancel := context.WithTimeout(s.servicesCtx, 5*time.Second)
	defer cancel()
	players, err := s.media.List(ctx)
	if err != nil || action == "List" {
		return players, err
	}
	if p.Player != "" {
		players = matchMediaPlayers(players, p.Player)
		if len(players) == 0 {
			return nil, fmt.Errorf("no MPRIS player matches %q", p.Player)
		}
	}
	if p.All {
		results := make([]mediaPlayerResult, 0, len(players))
		for _, player := range players {
			result, err := s.media.Execute(ctx, player, action, p.Value, p.Key)
			entry := mediaPlayerResult{Player: player}
			if err != nil {
				entry.Error = err.Error()
			} else {
				entry.Result = mediaResult(result)
			}
			results = append(results, entry)
		}
		return results, nil
	}
	if len(players) == 0 {
		return nil, fmt.Errorf("no MPRIS players found")
	}
	var unsupported error
	for _, player := range players {
		result, err := s.media.Execute(ctx, player, action, p.Value, p.Key)
		if err == nil {
			return mediaResult(result), nil
		}
		if !errors.Is(err, mpris.ErrUnsupported) {
			return nil, fmt.Errorf("%s: %w", player, err)
		}
		if unsupported == nil {
			unsupported = fmt.Errorf("%s: %w", player, err)
		}
	}
	return nil, unsupported
}

func mediaResult(result any) any {
	if result == nil {
		return "ok"
	}
	return result
}

func matchMediaPlayers(players []string, selector string) []string {
	var instances []string
	for _, player := range players {
		if player == selector {
			instances = append([]string{player}, instances...)
		} else if strings.HasPrefix(player, selector+".") {
			instances = append(instances, player)
		}
	}
	return instances
}
