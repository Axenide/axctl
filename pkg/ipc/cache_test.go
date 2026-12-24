package ipc

import "testing"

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
