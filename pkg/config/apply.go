package config

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"axctl/pkg/ipc"
)

// RendererRegistry maps backend names ("hyprland", "niri", "mango") to
// descriptors used for the headless rendering pass. The composition root
// builds it from adapter instances; pkg/config itself never imports a
// concrete adapter.
type RendererRegistry map[string]ipc.BackendDescriptor

// ApplyConfig generates the static configuration files for every compositor
// whose [target] is declared in the TOML. The active compositor is written
// through its live ConfigHandler so it can reload; the inactive ones are
// rendered headlessly via their pure ConfigGenerator so the files are
// always ready, regardless of which compositor is running.
//
// configDir is the directory of the TOML file that declared the
// configuration. It is used to resolve relative paths declared in the
// [target] section.
func ApplyConfig(cfg *TOMLConfig, compositor ipc.Compositor, configDir string) error {
	return ApplyConfigWithRenderers(cfg, compositor, configDir, nil)
}

// ApplyConfigWithRenderers is ApplyConfig with an explicit renderer registry
// for the headless pass. A nil registry (or a missing entry) skips rendering
// that inactive backend; the active compositor is always written through its
// live handler.
func ApplyConfigWithRenderers(cfg *TOMLConfig, compositor ipc.Compositor, configDir string, renderers RendererRegistry) error {
	fmt.Printf("[axctl-config] Generating static config file\n")
	ipcCfg := cfg.ToIPCConfig()

	var hyprlandTarget, niriTarget, mangoTarget string
	if cfg != nil && cfg.Target != nil {
		hyprlandTarget = cfg.Target.Hyprland
		niriTarget = cfg.Target.Niri
		mangoTarget = cfg.Target.Mango
	}
	paths := PathsForCompositorWithTarget(compositor, hyprlandTarget, niriTarget, mangoTarget, configDir)

	handler := NewConfigHandlerWithOutput(compositor, paths.Primary(), paths.Alt())
	if err := handler.ApplyConfig(ipcCfg); err != nil {
		return fmt.Errorf("failed to apply config: %w", err)
	}
	if cfg.Input != nil {
		if err := applyKeyboardConfig(compositor, cfg.Input.Keyboard); err != nil {
			return fmt.Errorf("failed to apply keyboard config: %w", err)
		}
	}

	// Headless pass: render the inactive compositors whose targets are
	// declared. Only the file write — no reload, since the compositor
	// isn't running.
	activeName := ipc.BackendNameOf(compositor)

	if activeName != "hyprland" && hyprlandTarget != "" {
		desc := renderers["hyprland"]
		if desc == nil {
			return fmt.Errorf("no renderer registered for hyprland")
		}
		resolved := ResolveTargetPath(hyprlandTarget, configDir)
		split := splitHyprlandPath(resolved)
		primary, alt := split.Primary(), split.Alt()
		hyprGen, luaGen := desc.ConfigGenerators()
		if err := writeConfig(hyprGen, primary, ipcCfg); err != nil {
			return err
		}
		// Hyprland has a Lua side too — render it with the Lua generator.
		// Doing it headlessly keeps the .lua ready without touching Hyprland.
		var luaB strings.Builder
		if luaGen != nil {
			luaStartup := luaGen.GenerateStartupLua(ipcCfg.Exec, ipcCfg.ExecOnce)
			if luaStartup != "" {
				luaB.WriteString(luaStartup)
				luaB.WriteString("\n")
			}
			luaB.WriteString(luaGen.GenerateAppearanceLua(ipcCfg.Appearance))
			luaB.WriteString("\n")
			luaB.WriteString(luaGen.GenerateKeybindsLua(ipcCfg.Keybinds))
			luaB.WriteString("\n")
			luaB.WriteString(luaGen.GenerateWindowRulesLua(ipcCfg.WindowRules))
			luaB.WriteString("\n")
			luaB.WriteString(luaGen.GenerateLayerRulesLua(ipcCfg.LayerRules))
			if err := os.WriteFile(alt, []byte(luaB.String()), 0644); err != nil {
				return fmt.Errorf("failed to write Lua config to %s: %w", alt, err)
			}
			fmt.Printf("Lua config written to: %s\n", alt)
		}
	}
	for _, inactive := range []struct {
		name   string
		target string
	}{{"niri", niriTarget}, {"mango", mangoTarget}} {
		if activeName == inactive.name || inactive.target == "" {
			continue
		}
		desc := renderers[inactive.name]
		if desc == nil {
			return fmt.Errorf("no renderer registered for %s", inactive.name)
		}
		gen, _ := desc.ConfigGenerators()
		if err := writeConfig(gen, ResolveTargetPath(inactive.target, configDir), ipcCfg); err != nil {
			return err
		}
	}

	return nil
}

type keyboardLayoutSetter interface {
	SetKeyboardLayouts(layouts string, variants string) error
}

func applyKeyboardConfig(compositor keyboardLayoutSetter, keyboard *KeyboardConfig) error {
	if keyboard == nil || strings.TrimSpace(keyboard.Layouts) == "" {
		return nil
	}
	return compositor.SetKeyboardLayouts(strings.TrimSpace(keyboard.Layouts), strings.TrimSpace(keyboard.Variants))
}

// writeConfig renders the universal config with the given generator and
// writes it to path. It does NOT reload the compositor — the headless pass
// owns this helper and the inactives aren't running.
func writeConfig(gen ipc.ConfigGenerator, path string, payload ipc.ConfigUniversal) error {
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		return fmt.Errorf("failed to create directory %s: %w", filepath.Dir(path), err)
	}
	var b strings.Builder
	startup := gen.GenerateStartup(payload.Exec, payload.ExecOnce)
	if startup != "" {
		b.WriteString(startup)
		b.WriteString("\n")
	}
	b.WriteString(gen.GenerateAppearance(payload.Appearance))
	b.WriteString("\n")
	b.WriteString(gen.GenerateKeybinds(payload.Keybinds))
	b.WriteString("\n")
	b.WriteString(gen.GenerateWindowRules(payload.WindowRules))
	b.WriteString("\n")
	b.WriteString(gen.GenerateLayerRules(payload.LayerRules))
	if err := os.WriteFile(path, []byte(b.String()), 0644); err != nil {
		return fmt.Errorf("failed to write config to %s: %w", path, err)
	}
	fmt.Printf("Config written to: %s\n", path)
	return nil
}
