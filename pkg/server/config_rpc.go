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
		return s.bundle.Configs.GetConfig(p.Key)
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
		return nil, s.bundle.Configs.SetConfig(p.Key, p.Value)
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
		handler := config.NewConfigHandler(s.bundle)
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
				err = s.bundle.Configs.BatchConfig(runtimeConfigs)
			}
			return nil, err
		}
		return nil, s.bundle.Configs.BatchConfig(p.Configs)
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
		s.applyMu.Lock()
		err := s.bundle.Configs.BatchKeybinds(p.Payload)
		if err == nil {
			if serr := s.mergeKeybindsPayload(p.Payload); serr == nil {
				s.syncKeyMonitor()
			}
		}
		s.applyMu.Unlock()
		return nil, err
	case "RawBatch":
		var p struct {
			Command string `json:"command"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, s.bundle.Configs.RawBatch(p.Command)
	case "Reload":
		return nil, s.bundle.Configs.ReloadConfig()
	case "GetAnimations":
		return s.bundle.Configs.GetAnimations()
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
			return nil, s.applyModifierBind(bind)
		}
		return nil, s.bundle.Configs.BindKey(p.Mods, p.Key, p.Command)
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
			return nil, s.applyModifierUnbind(p.Mods, p.Key)
		}
		return nil, s.bundle.Configs.UnbindKey(p.Mods, p.Key)
	}
	return nil, fmt.Errorf("method not found")
}

// applyModifierBind plans, applies to the compositor (except on niri,
// where keymon executes modifier-alone binds locally), and commits only
// on success. Serialized with other config mutations via applyMu.
func (s *Server) applyModifierBind(bind ipc.Keybind) error {
	s.applyMu.Lock()
	defer s.applyMu.Unlock()
	planned, perr := s.cfgState.PlanApplyKeybinds(ipc.BatchKeybindsPayload{Binds: []ipc.Keybind{bind}})
	var err error
	if !s.isNiri() {
		if b, merr := json.Marshal(ipc.BatchKeybindsPayload{Binds: []ipc.Keybind{bind}}); merr == nil {
			err = s.bundle.Configs.BatchKeybinds(string(b))
		} else {
			err = merr
		}
	}
	if err != nil {
		return err
	}
	if perr == nil {
		s.cfgState.Commit(planned)
		s.syncKeyMonitor()
	}
	return nil
}

// applyModifierUnbind is the unbind counterpart of applyModifierBind.
func (s *Server) applyModifierUnbind(mods, key string) error {
	s.applyMu.Lock()
	defer s.applyMu.Unlock()
	planned, perr := s.cfgState.PlanApplyKeybinds(ipc.BatchKeybindsPayload{
		Unbinds: []ipc.KeybindTarget{{Modifiers: strings.Fields(mods), Key: key}},
	})
	var err error
	if !s.isNiri() {
		err = s.bundle.Configs.UnbindKey(mods, key)
	}
	if err != nil {
		return err
	}
	if perr == nil {
		s.cfgState.Commit(planned)
		s.syncKeyMonitor()
	}
	return nil
}
