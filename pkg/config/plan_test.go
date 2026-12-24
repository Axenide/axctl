package config

import "testing"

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
