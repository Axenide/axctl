package server

import (
	"path/filepath"
	"testing"

	"axctl/pkg/ipc"
	"axctl/pkg/ipc/mock"
)

func gapsInner(t *testing.T, s *ConfigState) int {
	t.Helper()
	v, err := s.GetKey("gaps.inner")
	if err != nil {
		t.Fatalf("GetKey: %v", err)
	}
	if i, ok := v.(int); ok {
		return i
	}
	if f, ok := v.(float64); ok {
		return int(f)
	}
	t.Fatalf("unexpected gaps.inner type %T", v)
	return 0
}

func TestConfigStatePlanDoesNotCommitUntilCommit(t *testing.T) {
	s := seededConfigState()
	before := gapsInner(t, s)
	planned, err := s.PlanSetKey("gaps.inner", 99)
	if err != nil {
		t.Fatalf("PlanSetKey: %v", err)
	}
	if got := gapsInner(t, s); got != before {
		t.Fatalf("plan leaked into cache: got %d want %d", got, before)
	}
	s.Commit(planned)
	if got := gapsInner(t, s); got != 99 {
		t.Fatalf("after commit: got %d want 99", got)
	}
}

func TestApplyGeneratedConfigFailureLeavesCacheUnchanged(t *testing.T) {
	srv := NewWithOptions(mock.NewCompositor(), filepath.Join(t.TempDir(), "s.sock"), &Options{DisableIdle: true})
	defer srv.Close()
	srv.cfgState = seededConfigState()
	before := gapsInner(t, srv.cfgState)
	// The mock has no config generator, so the handler fails before reload.
	err := srv.applyGeneratedConfig(func(st *ConfigState) (ipc.ConfigUniversal, error) {
		return st.PlanSetKey("gaps.inner", 123)
	})
	if err == nil {
		t.Fatal("expected handler failure for mock compositor")
	}
	if got := gapsInner(t, srv.cfgState); got != before {
		t.Fatalf("failed apply mutated cache: got %d want %d", got, before)
	}
}
