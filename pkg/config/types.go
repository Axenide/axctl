package config

import "axctl/pkg/ipc"

// TOMLConfig is the top-level configuration structure parsed from TOML files.
type TOMLConfig struct {
	Include     []string           `toml:"include,omitempty"`
	Target      *TargetConfig      `toml:"target,omitempty"`
	Appearance  *AppearanceConfig  `toml:"appearance,omitempty"`
	General     *GeneralConfig     `toml:"general,omitempty"`
	Input       *InputConfig       `toml:"input,omitempty"`
	Clipboard   *ClipboardConfig   `toml:"clipboard,omitempty"`
	Network     *NetworkConfig     `toml:"network,omitempty"`
	Audio       *AudioConfig       `toml:"audio,omitempty"`
	Bluetooth   *BluetoothConfig   `toml:"bluetooth,omitempty"`
	Keybinds    []KeybindConfig    `toml:"keybinds,omitempty"`
	WindowRules []WindowRuleConfig `toml:"window_rules,omitempty"`
	LayerRules  []LayerRuleConfig  `toml:"layer_rules,omitempty"`
	Startup     *StartupConfig     `toml:"startup,omitempty"`
	Exec        interface{}        `toml:"exec,omitempty"`
	ExecOnce    interface{}        `toml:"exec-once,omitempty"`
}

type ClipboardConfig struct {
	Enabled *bool `toml:"enabled,omitempty"`
	History *bool `toml:"history,omitempty"`
}

type AudioConfig struct {
	Enabled *bool  `toml:"enabled,omitempty"`
	Backend string `toml:"backend,omitempty"`
}

type BluetoothConfig struct {
	Enabled         *bool   `toml:"enabled,omitempty"`
	AgentCapability *string `toml:"agent_capability,omitempty"`
}

type NetworkConfig struct {
	Enabled      *bool  `toml:"enabled,omitempty"`
	WifiBackend  string `toml:"wifi_backend,omitempty"`
	LinkBackend  string `toml:"link_backend,omitempty"`
	VpnBackend   string `toml:"vpn_backend,omitempty"`
	RadioBackend string `toml:"radio_backend,omitempty"`
}

// TargetConfig declares where the generated compositor configuration files
// should be written. Each field is optional; unset fields fall back to the
// compositor's default output paths. Paths starting with "~/" or "~" are
// expanded against $HOME; relative paths are resolved against the directory
// of the TOML file that defined the [target] section.
type TargetConfig struct {
	Hyprland string `toml:"hyprland,omitempty"`
	Niri     string `toml:"niri,omitempty"`
	Mango    string `toml:"mango,omitempty"`
}

type StartupConfig struct {
	Exec     interface{} `toml:"exec,omitempty"`
	ExecOnce interface{} `toml:"exec-once,omitempty"`
}

type GeneralConfig struct {
	Layout                  string            `toml:"layout,omitempty"`
	WorkspaceLayoutsEnabled bool              `toml:"workspace_layouts_enabled,omitempty"`
	WorkspaceLayouts        map[string]string `toml:"workspace_layouts,omitempty"`
}

// Appearance sub-configs are the ipc universal model itself: the ipc
// structs carry both json and toml tags, so TOML decoding fills them
// directly and no field-by-field mirror/conversion remains.
type AppearanceConfig = ipc.ConfigAppearance
type GapsConfig = ipc.Gaps
type BorderConfig = ipc.Border
type OpacityConfig = ipc.Opacity
type BlurConfig = ipc.Blur
type ShadowConfig = ipc.Shadow
type AnimationsConfig = ipc.Animations

// InputConfig holds input-related configuration.
type InputConfig struct {
	Keyboard *KeyboardConfig `toml:"keyboard,omitempty"`
}

// KeyboardConfig holds keyboard layout configuration.
type KeyboardConfig struct {
	Layouts  string `toml:"layouts,omitempty"`
	Variants string `toml:"variants,omitempty"`
}

// KeybindConfig is ipc.Keybind (dual json/toml tagged).
type KeybindConfig = ipc.Keybind

// WindowRuleConfig is ipc.WindowRule (dual json/toml tagged). It supports
// both legacy single-line syntax (match, rule, action) and block syntax
// with individual window rule properties.
type WindowRuleConfig = ipc.WindowRule

// LayerRuleConfig is ipc.LayerRule (dual json/toml tagged).
type LayerRuleConfig = ipc.LayerRule

// ToIPCConfig converts the TOML configuration to the IPC ConfigUniversal type.
func (c *TOMLConfig) ToIPCConfig() ipc.ConfigUniversal {
	var cfg ipc.ConfigUniversal

	if c.Appearance != nil {
		cfg.Appearance = *c.Appearance
	}

	if c.General != nil {
		if c.General.Layout != "" {
			cfg.Appearance.Layout = &c.General.Layout
		}
		if c.General.WorkspaceLayoutsEnabled || c.General.WorkspaceLayouts != nil {
			cfg.Appearance.WorkspaceLayoutsEnabled = true
			cfg.Appearance.WorkspaceLayouts = make(map[string]string, len(c.General.WorkspaceLayouts))
			for key, layout := range c.General.WorkspaceLayouts {
				cfg.Appearance.WorkspaceLayouts[key] = layout
			}
		}
	}

	if len(c.Keybinds) > 0 {
		cfg.Keybinds = ipc.ConfigKeybinds{
			Custom: c.Keybinds,
		}
	}

	cfg.WindowRules = c.WindowRules

	cfg.LayerRules = c.LayerRules

	if c.Startup != nil {
		appendExecCommands(&cfg.Exec, c.Startup.Exec)
		appendExecCommands(&cfg.ExecOnce, c.Startup.ExecOnce)
	}

	appendExecCommands(&cfg.Exec, c.Exec)
	appendExecCommands(&cfg.ExecOnce, c.ExecOnce)

	return cfg
}

func appendExecCommands(dst *[]string, raw interface{}) {
	if raw == nil {
		return
	}

	switch value := raw.(type) {
	case string:
		if value != "" {
			*dst = append(*dst, value)
		}
	case []string:
		for _, item := range value {
			if item != "" {
				*dst = append(*dst, item)
			}
		}
	case []interface{}:
		for _, item := range value {
			str, ok := item.(string)
			if ok && str != "" {
				*dst = append(*dst, str)
			}
		}
	}
}

// ToBatchKeybindsPayload converts keybinds to the IPC batch payload format.
func (c *TOMLConfig) ToBatchKeybindsPayload() ipc.BatchKeybindsPayload {
	var payload ipc.BatchKeybindsPayload
	for _, kb := range c.Keybinds {
		payload.Binds = append(payload.Binds, kb)
	}
	return payload
}
