package server

import (
	"context"
	"encoding/json"
	"fmt"
	"time"

	"axctl/pkg/bluetooth"
	"axctl/pkg/config"
)

func (s *Server) ApplyBluetoothConfig(cfg config.BluetoothConfig) {
	if s.bluetooth == nil {
		return
	}
	if cfg.AgentCapability == nil || *cfg.AgentCapability == "" {
		return
	}
	capability := *cfg.AgentCapability
	ctx := context.Background()
	if st, err := s.bluetooth.Status(ctx); err == nil && st.AgentCapability == capability {
		return
	}
	if err := s.bluetooth.SetAgentCapability(ctx, capability); err != nil {
		fmt.Printf("Warning: Failed to apply Bluetooth agent capability: %v\n", err)
	}
}

func (s *Server) DisableBluetoothService() {
	if s.bluetooth == nil {
		return
	}
	_ = s.bluetooth.Close()
	s.bluetooth = bluetooth.NewService(&bluetooth.Options{Disabled: true})
	s.bluetooth.SetOnEvent(s.broadcastBluetoothEvent)
}

func (s *Server) broadcastBluetoothEvent(ev bluetooth.Event) {
	method := "Event.BluetoothChanged"
	switch ev.Type {
	case "adapter-changed":
		method = "Event.BluetoothAdapterChanged"
	case "device-changed":
		method = "Event.BluetoothDeviceChanged"
	case "pairing-prompt":
		method = "Event.BluetoothPairingPrompt"
	case "pairing-canceled":
		method = "Event.BluetoothPairingCanceled"
	case "agent-changed":
		method = "Event.BluetoothAgentChanged"
	case "service-changed":
		method = "Event.BluetoothServiceChanged"
	}
	s.broadcastStandaloneEvent(method, ev)
}

func (s *Server) handleBluetooth(action string, raw json.RawMessage) (any, error) {
	svc := s.bluetooth
	if svc == nil {
		return nil, fmt.Errorf("bluetooth service unavailable")
	}
	ctx := context.Background()
	decode := func(v any) error {
		if len(raw) == 0 {
			return nil
		}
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
	case "Adapters":
		return svc.Adapters(ctx)
	case "AdapterSet":
		var p bluetooth.AdapterSetRequest
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.AdapterSet(ctx, p)
	case "DiscoveryFilters":
		var p struct {
			Adapter string `json:"adapter"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return svc.DiscoveryFilters(ctx, p.Adapter)
	case "DiscoveryStart":
		var p struct {
			Adapter string                     `json:"adapter"`
			Filter  *bluetooth.DiscoveryFilter `json:"filter"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.DiscoveryStart(ctx, p.Adapter, p.Filter)
	case "DiscoveryStop":
		var p struct {
			Adapter string `json:"adapter"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.DiscoveryStop(ctx, p.Adapter)
	case "Scan":
		var p struct {
			Adapter    string                     `json:"adapter"`
			DurationMs int64                      `json:"duration_ms"`
			Filter     *bluetooth.DiscoveryFilter `json:"filter"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return svc.Scan(ctx, p.Adapter, time.Duration(p.DurationMs)*time.Millisecond, p.Filter)
	case "Devices":
		var p struct {
			Adapter string `json:"adapter"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return svc.Devices(ctx, p.Adapter)
	case "DeviceGet":
		var p struct {
			Adapter string `json:"adapter"`
			Device  string `json:"device"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return svc.DeviceGet(ctx, p.Adapter, p.Device)
	case "Pair":
		var p struct {
			Adapter string `json:"adapter"`
			Device  string `json:"device"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.Pair(ctx, p.Adapter, p.Device)
	case "CancelPairing":
		var p struct {
			Adapter string `json:"adapter"`
			Device  string `json:"device"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.CancelPairing(ctx, p.Adapter, p.Device)
	case "Connect":
		var p struct {
			Adapter string `json:"adapter"`
			Device  string `json:"device"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.Connect(ctx, p.Adapter, p.Device)
	case "Disconnect":
		var p struct {
			Adapter string `json:"adapter"`
			Device  string `json:"device"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.Disconnect(ctx, p.Adapter, p.Device)
	case "ConnectProfile":
		var p struct {
			Adapter string `json:"adapter"`
			Device  string `json:"device"`
			UUID    string `json:"uuid"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.ConnectProfile(ctx, p.Adapter, p.Device, p.UUID)
	case "DisconnectProfile":
		var p struct {
			Adapter string `json:"adapter"`
			Device  string `json:"device"`
			UUID    string `json:"uuid"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.DisconnectProfile(ctx, p.Adapter, p.Device, p.UUID)
	case "RemoveDevice":
		var p struct {
			Adapter string `json:"adapter"`
			Device  string `json:"device"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.RemoveDevice(ctx, p.Adapter, p.Device)
	case "DeviceSet":
		var p bluetooth.DeviceSetRequest
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.DeviceSet(ctx, p)
	case "PairingPending":
		return svc.PairingPending(ctx)
	case "PairingReply":
		var p bluetooth.ReplyRequest
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.PairingReply(ctx, p)
	case "PairingCancel":
		var p struct {
			ID string `json:"id"`
		}
		if err := decode(&p); err != nil {
			return nil, err
		}
		return nil, svc.PairingCancel(ctx, p.ID)
	}
	return nil, fmt.Errorf("method not found")
}
