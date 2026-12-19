package server

import (
	"errors"
	"strings"
	"testing"
)

func TestRequestDecoderAppliesLimitPerValue(t *testing.T) {
	valid := "{\n\"id\":1}"
	oversized := `{"params":"` + strings.Repeat("x", 40) + `"}`
	dec := newRequestDecoder(strings.NewReader(valid+valid+oversized), 16)
	for range 2 {
		var req Request
		if err := dec.Decode(&req); err != nil || req.ID != float64(1) {
			t.Fatalf("request = %#v, %v", req, err)
		}
	}
	var req Request
	if err := dec.Decode(&req); !errors.Is(err, errRequestTooLarge) {
		t.Fatalf("oversized request error = %v", err)
	}
}
