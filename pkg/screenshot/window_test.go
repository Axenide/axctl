package screenshot

import (
	"errors"
	"testing"
)

func TestMatchToplevelByIdentifier(t *testing.T) {
	cands := []*toplevelInfo{
		{identifier: "aaa", appID: "org.term", title: "one"},
		{identifier: "bbb", appID: "org.term", title: "one"},
	}
	got, ok := matchToplevel(cands, "bbb", "org.term", "one")
	if !ok || got.identifier != "bbb" {
		t.Fatalf("got %v ok=%v", got, ok)
	}
}

func TestMatchToplevelByAppAndTitle(t *testing.T) {
	cands := []*toplevelInfo{
		{identifier: "1", appID: "org.term", title: "one"},
		{identifier: "2", appID: "org.term", title: "two"},
		{identifier: "3", appID: "org.web", title: "two"},
	}
	got, ok := matchToplevel(cands, "", "org.term", "two")
	if !ok || got.identifier != "2" {
		t.Fatalf("got %v ok=%v", got, ok)
	}
}

func TestMatchToplevelByTitleOnly(t *testing.T) {
	cands := []*toplevelInfo{
		{identifier: "1", appID: "org.term", title: "one"},
		{identifier: "2", appID: "org.web", title: "two"},
	}
	got, ok := matchToplevel(cands, "", "", "two")
	if !ok || got.identifier != "2" {
		t.Fatalf("got %v ok=%v", got, ok)
	}
}

func TestMatchToplevelAmbiguousTitle(t *testing.T) {
	cands := []*toplevelInfo{
		{identifier: "1", appID: "org.term", title: "term"},
		{identifier: "2", appID: "org.term", title: "term"},
	}
	if got, ok := matchToplevel(cands, "", "org.term", "term"); ok || got != nil {
		t.Fatalf("ambiguous must not match, got %v ok=%v", got, ok)
	}
}

func TestStartSessionValidation(t *testing.T) {
	svc := NewService()
	if _, err := svc.StartSession(Request{Mode: ModeMonitor}, func(Frame) {}, nil); err == nil {
		t.Fatal("monitor mode without monitor must fail")
	}
	if _, err := svc.StartSession(Request{Mode: ModeAll}, nil, nil); err == nil {
		t.Fatal("nil frame callback must fail")
	}
	if _, err := svc.StartSession(Request{Mode: Mode(99)}, func(Frame) {}, nil); err == nil {
		t.Fatal("unknown mode must fail")
	}
}

func TestWindowHiddenError(t *testing.T) {
	boom := errors.New("boom")
	if err := windowHiddenError(Request{WindowHidden: true}, boom); err == nil {
		t.Fatal("hidden window with surface failure must error instead of cropping")
	}
	if err := windowHiddenError(Request{}, boom); err != nil {
		t.Fatalf("visible window may fall back to crop: %v", err)
	}
	if err := windowHiddenError(Request{WindowHidden: true}, nil); err != nil {
		t.Fatalf("no surface failure, no error: %v", err)
	}
}

func TestMatchToplevelNoMatch(t *testing.T) {
	cands := []*toplevelInfo{{identifier: "1", appID: "org.term", title: "one"}}
	if _, ok := matchToplevel(cands, "nope", "org.web", "missing"); ok {
		t.Fatal("expected no match")
	}
}
