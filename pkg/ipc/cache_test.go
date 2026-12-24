package ipc

import (
	"reflect"
	"testing"
)

func TestStateCacheReturnsCopies(t *testing.T) {
	c := NewStateCache()
	c.SetWindows([]Window{{ID: "1", Title: "one"}})
	got := c.GetWindows()
	got[0].Title = "mutated"
	got = append(got, Window{ID: "2"})
	fresh := c.GetWindows()
	if len(fresh) != 1 || fresh[0].Title != "one" {
		t.Fatalf("cache aliased by caller mutation: %+v", fresh)
	}
	// Setter must not alias the caller's slice either.
	input := []Window{{ID: "9"}}
	c.SetWindows(input)
	input[0].ID = "changed"
	if c.GetWindows()[0].ID != "9" {
		t.Fatalf("setter aliased input slice: %+v", c.GetWindows()[0])
	}
}

func TestStateCacheUpdateWindowGeometry(t *testing.T) {
	c := NewStateCache()
	c.SetWindows([]Window{
		{ID: "1", X: 1, Y: 2, Width: 3, Height: 4},
		{ID: "2", X: 5, Y: 6, Width: 7, Height: 8},
	})
	if !c.UpdateWindowGeometry("1", 10, 20, 300, 400) {
		t.Fatal("expected true for known id")
	}
	got := c.GetWindows()
	if len(got) != 2 {
		t.Fatalf("expected 2 windows, got %+v", got)
	}
	if got[0].X != 10 || got[0].Y != 20 || got[0].Width != 300 || got[0].Height != 400 {
		t.Fatalf("geometry not updated: %+v", got[0])
	}
	if got[1].ID != "2" || got[1].X != 5 || got[1].Y != 6 || got[1].Width != 7 || got[1].Height != 8 {
		t.Fatalf("other window changed: %+v", got[1])
	}
	before := c.GetWindows()
	if c.UpdateWindowGeometry("unknown", 0, 0, 0, 0) {
		t.Fatal("expected false for unknown id")
	}
	if after := c.GetWindows(); !reflect.DeepEqual(before, after) {
		t.Fatalf("windows changed on unknown id: before=%+v after=%+v", before, after)
	}
}
