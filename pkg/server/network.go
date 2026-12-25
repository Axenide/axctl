package server

import (
	"context"
	"encoding/json"
	"fmt"

	"axctl/pkg/network"
)

func (s *Server) ApplyNetworkConfig(wifiBackend, linkBackend, vpnBackend, radioBackend string) {
	if s.network == nil {
		return
	}
	s.network.SetPreferences(wifiBackend, linkBackend, vpnBackend, radioBackend)
}

func (s *Server) DisableNetworkService() {
	if s.network == nil {
		return
	}
	_ = s.network.Close()
	s.network = network.NewService(&network.Options{Disabled: true})
	s.network.SetOnEvent(s.broadcastNetworkEvent)
}

func (s *Server) broadcastNetworkEvent(ev network.Event) {
	method := ""
	switch ev.Type {
	case "device-changed":
		method = "Event.NetworkDeviceChanged"
	case "connection-changed":
		method = "Event.NetworkConnectionChanged"
	case "wifi-scan-done":
		method = "Event.NetworkWifiScanDone"
	case "radio-changed":
		method = "Event.NetworkRadioChanged"
	default:
		method = "Event.NetworkChanged"
	}
	s.broadcastStandaloneEvent(method, ev)
}

func (s *Server) handleNetwork(action string, raw json.RawMessage) (any, error) {
	svc := s.network
	if svc == nil {
		return nil, fmt.Errorf("network service unavailable")
	}
	ctx := context.Background()
	switch action {
	case "Status":
		return svc.Status(ctx)
	case "Capabilities":
		return svc.Capabilities(ctx)
	case "Devices":
		return svc.Devices(ctx)
	case "Routes":
		return svc.Routes(ctx)
	case "WifiNetworks":
		var p struct {
			Device string `json:"device"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return svc.AccessPoints(ctx, p.Device, false)
	case "WifiScan":
		var p struct {
			Device string `json:"device"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return svc.AccessPoints(ctx, p.Device, true)
	case "WifiConnect":
		var p network.ConnectRequest
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if p.SSID == "" && p.BSSID == "" {
			return nil, fmt.Errorf("ssid or bssid is required")
		}
		return nil, svc.ConnectWifi(ctx, p)
	case "WifiDisconnect":
		var p struct {
			Device string `json:"device"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if p.Device == "" {
			return nil, fmt.Errorf("device is required")
		}
		return nil, svc.DisconnectDevice(ctx, p.Device)
	case "WifiForget":
		var p struct {
			Device string `json:"device"`
			SSID   string `json:"ssid"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if p.SSID == "" {
			return nil, fmt.Errorf("ssid is required")
		}
		return nil, svc.ForgetWifi(ctx, p.Device, p.SSID)
	case "Profiles":
		return svc.Profiles(ctx)
	case "Activate":
		var p struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if p.ID == "" {
			return nil, fmt.Errorf("id is required")
		}
		return nil, svc.ActivateProfile(ctx, p.ID)
	case "Deactivate":
		var p struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if p.ID == "" {
			return nil, fmt.Errorf("id is required")
		}
		return nil, svc.DeactivateProfile(ctx, p.ID)
	case "Radios":
		return svc.Radios(ctx)
	case "RadioSet":
		var p struct {
			Kind    string `json:"kind"`
			Device  string `json:"device"`
			Powered bool   `json:"powered"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, svc.SetRadioPower(ctx, p.Kind, p.Device, p.Powered)
	case "HotspotStart":
		var p network.HotspotRequest
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if p.SSID == "" {
			return nil, fmt.Errorf("ssid is required")
		}
		return nil, svc.StartHotspot(ctx, p)
	case "HotspotStop":
		var p struct {
			Device string `json:"device"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if p.Device == "" {
			return nil, fmt.Errorf("device is required")
		}
		return nil, svc.StopHotspot(ctx, p.Device)
	}
	return nil, fmt.Errorf("method not found")
}
