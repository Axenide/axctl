package server

import (
	"encoding/json"
	"fmt"
	"strings"

	"axctl/pkg/config"
	"axctl/pkg/ipc"
)

func (s *Server) handleConfig(action string, raw json.RawMessage) (any, error) {
	switch action {
	case "Get":
		var p struct {
			Key string `json:"key"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if s.isNiri() || (s.isMango() && isCachedAppearanceKey(p.Key)) {
			return s.cfgState.GetKey(p.Key)
		}
		return s.configs.GetConfig(p.Key)
	case "Set":
		var p struct {
			Key   string      `json:"key"`
			Value interface{} `json:"value"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if s.isNiri() || (s.isMango() && isCachedAppearanceKey(p.Key)) {
			return nil, s.applyGeneratedConfig(func(st *config.ConfigState) (ipc.ConfigUniversal, error) {
				return st.PlanSetKey(p.Key, p.Value)
			})
		}
		return nil, s.configs.SetConfig(p.Key, p.Value)
	case "Apply":
		var p struct {
			Payload string `json:"payload"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		var payload ipc.ConfigUniversal
		if err := json.Unmarshal([]byte(p.Payload), &payload); err != nil {
			return nil, fmt.Errorf("invalid json payload: %v", err)
		}
		handler := config.NewConfigHandler(s.compositor)
		err := handler.ApplyConfig(payload)
		if err == nil {
			s.cfgState.Seed(payload)
			s.syncKeyMonitor()
		}
		return nil, err
	case "Batch":
		var p struct {
			Configs map[string]interface{} `json:"configs"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if s.isNiri() {
			return nil, s.applyGeneratedConfig(func(st *config.ConfigState) (ipc.ConfigUniversal, error) {
				return st.PlanSetKeys(p.Configs)
			})
		}
		if s.isMango() {
			stateConfigs := make(map[string]interface{})
			runtimeConfigs := make(map[string]interface{})
			for key, value := range p.Configs {
				if isCachedAppearanceKey(key) {
					stateConfigs[key] = value
				} else {
					runtimeConfigs[key] = value
				}
			}
			var err error
			if len(stateConfigs) > 0 {
				err = s.applyGeneratedConfig(func(st *config.ConfigState) (ipc.ConfigUniversal, error) {
					return st.PlanSetKeys(stateConfigs)
				})
			}
			if err == nil && len(runtimeConfigs) > 0 {
				err = s.configs.BatchConfig(runtimeConfigs)
			}
			return nil, err
		}
		return nil, s.configs.BatchConfig(p.Configs)
	case "KeybindsBatch":
		var p struct {
			Payload string `json:"payload"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if s.isNiri() || s.isMango() {
			var kbPayload ipc.BatchKeybindsPayload
			if uerr := json.Unmarshal([]byte(p.Payload), &kbPayload); uerr != nil {
				return nil, fmt.Errorf("invalid keybinds payload: %v", uerr)
			}
			return nil, s.applyGeneratedConfig(func(st *config.ConfigState) (ipc.ConfigUniversal, error) {
				return st.PlanApplyKeybinds(kbPayload)
			})
		}
		err := s.configs.BatchKeybinds(p.Payload)
		if serr := s.mergeKeybindsPayload(p.Payload); serr == nil {
			s.syncKeyMonitor()
		}
		return nil, err
	case "RawBatch":
		var p struct {
			Command string `json:"command"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, s.configs.RawBatch(p.Command)
	case "Reload":
		return nil, s.configs.ReloadConfig()
	case "GetAnimations":
		return s.configs.GetAnimations()
	case "BindKey":
		var p struct {
			Mods    string `json:"mods"`
			Key     string `json:"key"`
			Command string `json:"command"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if s.isMango() {
			bind := ipc.Keybind{
				Enabled: true, Modifiers: strings.Fields(p.Mods), Key: p.Key,
				Dispatcher: "exec", Argument: p.Command,
			}
			return nil, s.applyGeneratedConfig(func(st *config.ConfigState) (ipc.ConfigUniversal, error) {
				return st.PlanApplyKeybinds(ipc.BatchKeybindsPayload{Binds: []ipc.Keybind{bind}})
			})
		}
		if ipc.ModifierSelfGroupFromParts(strings.Fields(p.Mods), p.Key) != "" {
			bind := ipc.Keybind{
				Enabled:    true,
				Modifiers:  strings.Fields(p.Mods),
				Key:        p.Key,
				Dispatcher: "exec",
				Argument:   p.Command,
			}
			if _, aerr := s.cfgState.ApplyKeybinds(ipc.BatchKeybindsPayload{
				Binds: []ipc.Keybind{bind},
			}); aerr == nil {
				s.syncKeyMonitor()
			}
			var err error
			if !s.isNiri() {
				if b, merr := json.Marshal(ipc.BatchKeybindsPayload{Binds: []ipc.Keybind{bind}}); merr == nil {
					err = s.configs.BatchKeybinds(string(b))
				}
			}
			return nil, err
		}
		return nil, s.configs.BindKey(p.Mods, p.Key, p.Command)
	case "UnbindKey":
		var p struct {
			Mods string `json:"mods"`
			Key  string `json:"key"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if s.isMango() {
			return nil, s.applyGeneratedConfig(func(st *config.ConfigState) (ipc.ConfigUniversal, error) {
				return st.PlanApplyKeybinds(ipc.BatchKeybindsPayload{
					Unbinds: []ipc.KeybindTarget{{Modifiers: strings.Fields(p.Mods), Key: p.Key}},
				})
			})
		}
		if ipc.ModifierSelfGroupFromParts(strings.Fields(p.Mods), p.Key) != "" {
			if _, aerr := s.cfgState.ApplyKeybinds(ipc.BatchKeybindsPayload{
				Unbinds: []ipc.KeybindTarget{{Modifiers: strings.Fields(p.Mods), Key: p.Key}},
			}); aerr == nil {
				s.syncKeyMonitor()
			}
			var err error
			if !s.isNiri() {
				err = s.configs.UnbindKey(p.Mods, p.Key)
			}
			return nil, err
		}
		return nil, s.configs.UnbindKey(p.Mods, p.Key)
	}
	return nil, fmt.Errorf("method not found")
}
