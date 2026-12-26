package screenshot

import "testing"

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

func TestMatchToplevelNoMatch(t *testing.T) {
	cands := []*toplevelInfo{{identifier: "1", appID: "org.term", title: "one"}}
	if _, ok := matchToplevel(cands, "nope", "org.web", "missing"); ok {
		t.Fatal("expected no match")
	}
}
