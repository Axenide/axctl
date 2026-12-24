package server

import (
	"path/filepath"
	"testing"

	"axctl/pkg/config"
	"axctl/pkg/ipc"
	"axctl/pkg/ipc/mock"
)

func TestApplyGeneratedConfigFailureLeavesCacheUnchanged(t *testing.T) {
	srv := NewWithOptions(mock.NewCompositor().Bundle(), filepath.Join(t.TempDir(), "s.sock"), &Options{DisableIdle: true})
	defer srv.Close()
	inner := 8
	srv.cfgState = config.NewConfigState()
	srv.cfgState.Seed(ipc.ConfigUniversal{Appearance: ipc.ConfigAppearance{Gaps: &ipc.Gaps{Inner: &inner}}})
	before, err := srv.cfgState.GetKey("gaps.inner")
	if err != nil {
		t.Fatalf("GetKey before: %v", err)
	}
	err = srv.applyGeneratedConfig(func(st *config.ConfigState) (ipc.ConfigUniversal, error) {
		return st.PlanSetKey("gaps.inner", 123)
	})
	if err == nil {
		t.Fatal("expected handler failure for mock compositor")
	}
	after, err := srv.cfgState.GetKey("gaps.inner")
	if err != nil {
		t.Fatalf("GetKey after: %v", err)
	}
	if after != before {
		t.Fatalf("failed apply mutated cache: got %v want %v", after, before)
	}
}
