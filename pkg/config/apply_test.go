package config

import (
	"os"
	"path/filepath"
	"testing"

	"axctl/pkg/ipc"
	"axctl/pkg/ipc/hyprland"
	"axctl/pkg/ipc/mango"
	"axctl/pkg/ipc/mock"
	"axctl/pkg/ipc/niri"
)

type keyboardSetterStub struct {
	layouts  string
	variants string
	calls    int
}

func (s *keyboardSetterStub) SetKeyboardLayouts(layouts, variants string) error {
	s.layouts = layouts
	s.variants = variants
	s.calls++
	return nil
}

func TestApplyKeyboardConfig(t *testing.T) {
	setter := &keyboardSetterStub{}
	if err := applyKeyboardConfig(setter, &KeyboardConfig{Layouts: " us ", Variants: " altgr-intl "}); err != nil {
		t.Fatal(err)
	}
	if setter.calls != 1 || setter.layouts != "us" || setter.variants != "altgr-intl" {
		t.Fatalf("unexpected keyboard settings call: %+v", setter)
	}
}

func TestApplyKeyboardConfigSkipsEmptyLayout(t *testing.T) {
	setter := &keyboardSetterStub{}
	if err := applyKeyboardConfig(setter, &KeyboardConfig{Variants: "altgr-intl"}); err != nil {
		t.Fatal(err)
	}
	if setter.calls != 0 {
		t.Fatalf("expected no keyboard settings call, got %d", setter.calls)
	}
}

type registryStubCompositor struct {
	*mock.Compositor
}

func (s *registryStubCompositor) BackendName() string { return "niri" }
func (s *registryStubCompositor) ConfigGenerators() (ipc.ConfigGenerator, ipc.LuaConfigGenerator) {
	return &niri.Generator{}, nil
}
func (s *registryStubCompositor) ReloadConfig() error { return nil }

func TestApplyConfigWithRenderersHeadlessHyprland(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("XDG_CONFIG_HOME", dir)
	cfg := &TOMLConfig{Target: &TargetConfig{Hyprland: filepath.Join(dir, "hypr-out")}}
	comp := &registryStubCompositor{Compositor: mock.NewCompositor()}
	renderers := RendererRegistry{
		"hyprland": &hyprland.Hyprland{},
		"niri":     &niri.Niri{},
		"mango":    &mango.Mango{},
	}
	if err := ApplyConfigWithRenderers(cfg, ipc.BundleOf(comp), dir, renderers); err != nil {
		t.Fatalf("ApplyConfigWithRenderers: %v", err)
	}
	for _, p := range []string{
		filepath.Join(dir, "niri", "axctl.generated.kdl"),
		filepath.Join(dir, "hypr-out.conf"),
		filepath.Join(dir, "hypr-out.lua"),
	} {
		if _, err := os.Stat(p); err != nil {
			t.Fatalf("expected generated file %s: %v", p, err)
		}
	}
}

func TestApplyConfigWithRenderersMissingRegistryEntry(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("XDG_CONFIG_HOME", dir)
	cfg := &TOMLConfig{Target: &TargetConfig{Mango: filepath.Join(dir, "mango-out.conf")}}
	comp := &registryStubCompositor{Compositor: mock.NewCompositor()}
	if err := ApplyConfigWithRenderers(cfg, ipc.BundleOf(comp), dir, nil); err == nil {
		t.Fatal("expected error when mango renderer is not registered")
	}
}
