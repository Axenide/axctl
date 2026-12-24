package config

import (
	"axctl/pkg/ipc"
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

const luaBanner = "-- ▄    ▄▄▄  ▄▄ ▄▄  ▄▄▄▄ ▄▄▄▄▄▄ ▄▄    \n--  ▀▄ ██▀██ ▀█▄█▀ ██▀▀▀   ██   ██    \n-- ▄▀  ██▀██ ██ ██ ▀████   ██   ██▄▄▄ \n"

const confBanner = "# ▄    ▄▄▄  ▄▄ ▄▄  ▄▄▄▄ ▄▄▄▄▄▄ ▄▄    \n#  ▀▄ ██▀██ ▀█▄█▀ ██▀▀▀   ██   ██    \n# ▄▀  ██▀██ ██ ██ ▀████   ██   ██▄▄▄ \n"

const kdlBanner = "// ▄    ▄▄▄  ▄▄ ▄▄  ▄▄▄▄ ▄▄▄▄▄▄ ▄▄    \n//  ▀▄ ██▀██ ▀█▄█▀ ██▀▀▀   ██   ██    \n// ▄▀  ██▀██ ██ ██ ▀████   ██   ██▄▄▄ \n"

// bannerFor returns the ASCII banner in the comment syntax of the target
// config language: hyprlang and mango use '#', KDL only accepts '//'.
func bannerFor(gen ipc.ConfigGenerator, backendName string) string {
	if backendName == "niri" {
		return kdlBanner
	}
	return confBanner
}

// configReloader is the narrow port ConfigHandler needs from the
// compositor: reloading the (user-owned) config root after writing the
// generated file.
type configReloader interface {
	ReloadConfig() error
}

type ConfigHandler struct {
	compositor  configReloader
	generator   ipc.ConfigGenerator
	luaGen      ipc.LuaConfigGenerator
	paths       ConfigPaths
	backendName string
}

func NewConfigHandler(c ipc.Compositor) *ConfigHandler {
	return NewConfigHandlerWithOutput(c, "", "")
}

func NewConfigHandlerWithOutput(c ipc.Compositor, primaryPath, altPath string) *ConfigHandler {
	var gen ipc.ConfigGenerator
	var lg ipc.LuaConfigGenerator
	if d, ok := c.(ipc.BackendDescriptor); ok {
		gen, lg = d.ConfigGenerators()
	}

	paths := PathsForCompositor(c)
	if primaryPath != "" || altPath != "" {
		paths = NewConfigPaths(primaryPath, altPath)
	}

	handler := &ConfigHandler{generator: gen, luaGen: lg, paths: paths, backendName: ipc.BackendNameOf(c)}
	if c != nil {
		handler.compositor = c
	}
	return handler
}

func (h *ConfigHandler) OutputPath() string { return h.paths.Primary() }

func (h *ConfigHandler) ApplyConfig(payload ipc.ConfigUniversal) error {
	if h.generator == nil {
		return fmt.Errorf("ConfigGenerator not supported for this compositor")
	}
	startupStr := h.generator.GenerateStartup(payload.Exec, payload.ExecOnce)
	appStr := h.generator.GenerateAppearance(payload.Appearance)
	bindStr := h.generator.GenerateKeybinds(payload.Keybinds)
	rulesStr := h.generator.GenerateWindowRules(payload.WindowRules)
	layerStr := h.generator.GenerateLayerRules(payload.LayerRules)

	var fullConfig strings.Builder
	fullConfig.WriteString(bannerFor(h.generator, h.backendName))
	fullConfig.WriteString(startupStr)
	if startupStr != "" {
		fullConfig.WriteString("\n")
	}
	fullConfig.WriteString(appStr)
	fullConfig.WriteString("\n")
	fullConfig.WriteString(bindStr)
	fullConfig.WriteString("\n")
	fullConfig.WriteString(rulesStr)
	fullConfig.WriteString("\n")
	fullConfig.WriteString(layerStr)

	configPath := h.paths.Primary()
	if configPath == "" {
		configPath = DefaultOutputPath()
	}

	dir := filepath.Dir(configPath)
	if err := os.MkdirAll(dir, 0755); err != nil {
		return fmt.Errorf("failed to create directory %s: %w", dir, err)
	}

	if err := os.WriteFile(configPath, []byte(fullConfig.String()), 0644); err != nil {
		return fmt.Errorf("failed to write config to %s: %w", configPath, err)
	}
	fmt.Printf("Config written to: %s\n", configPath)

	if h.luaGen != nil && h.paths.Alt() != "" {
		luaStartup := h.luaGen.GenerateStartupLua(payload.Exec, payload.ExecOnce)
		luaApp := h.luaGen.GenerateAppearanceLua(payload.Appearance)
		luaBinds := h.luaGen.GenerateKeybindsLua(payload.Keybinds)
		luaRules := h.luaGen.GenerateWindowRulesLua(payload.WindowRules)
		luaLayers := h.luaGen.GenerateLayerRulesLua(payload.LayerRules)

		var luaConfig strings.Builder
		luaConfig.WriteString(luaBanner)
		if luaStartup != "" {
			luaConfig.WriteString("\n")
			luaConfig.WriteString(luaStartup)
		}
		luaConfig.WriteString("\n")
		luaConfig.WriteString(luaApp)
		luaConfig.WriteString("\n")
		luaConfig.WriteString(luaBinds)
		luaConfig.WriteString("\n")
		luaConfig.WriteString(luaRules)
		luaConfig.WriteString("\n")
		luaConfig.WriteString(luaLayers)

		luaPath := h.paths.Alt()
		if err := os.WriteFile(luaPath, []byte(luaConfig.String()), 0644); err != nil {
			return fmt.Errorf("failed to write Lua config to %s: %w", luaPath, err)
		}
		fmt.Printf("Lua config written to: %s\n", luaPath)
	}

	fmt.Printf("Generated Appearance:\n%s\n", appStr)
	fmt.Printf("Generated Keybinds:\n%s\n", bindStr)
	fmt.Printf("Generated Window Rules:\n%s\n", rulesStr)
	fmt.Printf("Generated Layer Rules:\n%s\n", layerStr)
	return h.loadGeneratedConfig(configPath)
}

func (h *ConfigHandler) loadGeneratedConfig(path string) error {
	// Always reload the compositor's current config root. The generated
	// file is designed to be included from the user's own config; switching
	// the root to it (niri's LoadConfigFile with a path, mango's
	// load_config_file) would replace the user's config until restart.
	if h.compositor == nil {
		return nil
	}
	return h.compositor.ReloadConfig()
}
