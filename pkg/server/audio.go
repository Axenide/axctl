package server

import (
	"context"
	"encoding/json"
	"fmt"

	"axctl/pkg/audio"
)

func (s *Server) ApplyAudioConfig(backend string) {
	if s.audio == nil {
		return
	}
	s.audio.SetPreferences(backend)
}

func (s *Server) DisableAudioService() {
	if s.audio == nil {
		return
	}
	_ = s.audio.Close()
	s.audio = audio.NewService(&audio.Options{Disabled: true})
	s.audio.SetOnEvent(s.broadcastAudioEvent)
}

func (s *Server) broadcastAudioEvent(ev audio.Event) {
	method := "Event.AudioChanged"
	switch ev.Facility {
	case "sink", "source", "server":
		method = "Event.AudioDeviceChanged"
	case "sink-input", "source-output":
		method = "Event.AudioStreamChanged"
	case "card":
		method = "Event.AudioCardChanged"
	}
	s.broadcastStandaloneEvent(method, ev)
}

func (s *Server) handleAudio(action string, raw json.RawMessage) (any, error) {
	svc := s.audio
	if svc == nil {
		return nil, fmt.Errorf("audio service unavailable")
	}
	ctx := context.Background()
	decode := func(v any) error {
		if err := json.Unmarshal(raw, v); err != nil {
			return fmt.Errorf("invalid params: %v", err)
		}
		return nil
	}
	switch action {
	case "Status":
		return svc.Status(ctx)
	case "Capabilities":
		return svc.Capabilities(ctx)
	case "Devices":
		var p struct {
			Kind string `json:"kind"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return svc.Devices(ctx, p.Kind)
	case "Streams":
		var p struct {
			Kind string `json:"kind"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return svc.Streams(ctx, p.Kind)
	case "Cards":
		return svc.Cards(ctx)
	case "SinkVolume", "SourceVolume":
		kind := "sink"
		if action == "SourceVolume" {
			kind = "source"
		}
		var p struct {
			Device string   `json:"device"`
			Volume *float64 `json:"volume"`
			Delta  *float64 `json:"delta"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		if p.Device == "" {
			return nil, fmt.Errorf("device is required")
		}
		if p.Volume != nil {
			return nil, svc.SetDeviceVolume(ctx, kind, p.Device, *p.Volume)
		}
		if p.Delta != nil {
			return nil, svc.AdjustDeviceVolume(ctx, kind, p.Device, *p.Delta)
		}
		return nil, fmt.Errorf("volume or delta is required")
	case "SinkMute", "SourceMute":
		kind := "sink"
		if action == "SourceMute" {
			kind = "source"
		}
		var p struct {
			Device string `json:"device"`
			Muted  *bool  `json:"muted"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		if p.Device == "" {
			return nil, fmt.Errorf("device is required")
		}
		if p.Muted == nil {
			return nil, fmt.Errorf("muted is required")
		}
		return nil, svc.SetDeviceMute(ctx, kind, p.Device, *p.Muted)
	case "DefaultSink", "DefaultSource":
		kind := "sink"
		if action == "DefaultSource" {
			kind = "source"
		}
		var p struct {
			Device string `json:"device"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		if p.Device == "" {
			return nil, fmt.Errorf("device is required")
		}
		return nil, svc.SetDefaultDevice(ctx, kind, p.Device)
	case "SinkPort", "SourcePort":
		kind := "sink"
		if action == "SourcePort" {
			kind = "source"
		}
		var p struct {
			Device string `json:"device"`
			Port   string `json:"port"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		if p.Device == "" {
			return nil, fmt.Errorf("device is required")
		}
		if p.Port == "" {
			return nil, fmt.Errorf("port is required")
		}
		return nil, svc.SetDevicePort(ctx, kind, p.Device, p.Port)
	case "SuspendSink", "SuspendSource":
		kind := "sink"
		if action == "SuspendSource" {
			kind = "source"
		}
		var p struct {
			Device    string `json:"device"`
			Suspended *bool  `json:"suspended"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		if p.Device == "" {
			return nil, fmt.Errorf("device is required")
		}
		if p.Suspended == nil {
			return nil, fmt.Errorf("suspended is required")
		}
		return nil, svc.SuspendDevice(ctx, kind, p.Device, *p.Suspended)
	case "StreamVolume":
		var p struct {
			Kind   string   `json:"kind"`
			Index  *uint32  `json:"index"`
			Volume *float64 `json:"volume"`
			Delta  *float64 `json:"delta"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		if p.Index == nil {
			return nil, fmt.Errorf("index is required")
		}
		if p.Volume != nil {
			return nil, svc.SetStreamVolume(ctx, p.Kind, *p.Index, *p.Volume)
		}
		if p.Delta != nil {
			return nil, svc.AdjustStreamVolume(ctx, p.Kind, *p.Index, *p.Delta)
		}
		return nil, fmt.Errorf("volume or delta is required")
	case "StreamMute":
		var p struct {
			Kind  string  `json:"kind"`
			Index *uint32 `json:"index"`
			Muted *bool   `json:"muted"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		if p.Index == nil {
			return nil, fmt.Errorf("index is required")
		}
		if p.Muted == nil {
			return nil, fmt.Errorf("muted is required")
		}
		return nil, svc.SetStreamMute(ctx, p.Kind, *p.Index, *p.Muted)
	case "StreamMove":
		var p struct {
			Kind   string  `json:"kind"`
			Index  *uint32 `json:"index"`
			Device string  `json:"device"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		if p.Index == nil {
			return nil, fmt.Errorf("index is required")
		}
		if p.Device == "" {
			return nil, fmt.Errorf("device is required")
		}
		return nil, svc.MoveStream(ctx, p.Kind, *p.Index, p.Device)
	case "StreamKill":
		var p struct {
			Kind  string  `json:"kind"`
			Index *uint32 `json:"index"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		if p.Index == nil {
			return nil, fmt.Errorf("index is required")
		}
		return nil, svc.KillStream(ctx, p.Kind, *p.Index)
	case "CardProfile":
		var p struct {
			Card    string `json:"card"`
			Profile string `json:"profile"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		if p.Card == "" {
			return nil, fmt.Errorf("card is required")
		}
		if p.Profile == "" {
			return nil, fmt.Errorf("profile is required")
		}
		return nil, svc.SetCardProfile(ctx, p.Card, p.Profile)
	}
	return nil, fmt.Errorf("method not found")
}
