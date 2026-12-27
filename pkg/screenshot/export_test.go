package screenshot

import "testing"

func TestMatchExportHandle(t *testing.T) {
	handles := []*exportHandle{
		{appID: "org.term", title: "one"},
		{appID: "org.term", title: "two"},
		{appID: "org.web", title: "two"},
	}
	got, ok := matchExportHandle(handles, "org.term", "two")
	if !ok || got.title != "two" || got.appID != "org.term" {
		t.Fatalf("app+title match = %v ok=%v", got, ok)
	}
	got, ok = matchExportHandle(handles, "", "one")
	if !ok || got.appID != "org.term" {
		t.Fatalf("title match = %v ok=%v", got, ok)
	}
	if _, ok := matchExportHandle(handles, "", "two"); ok {
		t.Fatal("ambiguous title must not match")
	}
	if _, ok := matchExportHandle(handles, "org.term", "missing"); ok {
		t.Fatal("missing title must not match")
	}
}
