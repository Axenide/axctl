package main

import "testing"

func TestBuildRPCParamsWindowCases(t *testing.T) {
	params, abort := buildRPCParams("Window.Resize", []string{"resize", "800", "600", "0x1"})
	if abort {
		t.Fatal("resize must not abort")
	}
	if params["width"] != 800 || params["height"] != 600 || params["id"] != "0x1" {
		t.Fatalf("resize params = %v", params)
	}
	params, abort = buildRPCParams("Window.Fullscreen", []string{"fullscreen", "1", "0x2"})
	if abort || params["state"] != true || params["id"] != "0x2" {
		t.Fatalf("fullscreen params = %v abort=%v", params, abort)
	}
}

func TestBuildRPCParamsInvalidBrightnessAborts(t *testing.T) {
	_, abort := buildRPCParams("Brightness.Set", []string{"set", "mon", "banana"})
	if !abort {
		t.Fatal("invalid brightness value must abort before RPC")
	}
	_, abort = buildRPCParams("Brightness.Set", []string{"set", "mon", "0.5"})
	if abort {
		t.Fatal("valid brightness value must not abort")
	}
}

func TestBuildRPCParamsAudioCases(t *testing.T) {
	params, abort := buildRPCParams("Audio.SinkVolume", []string{"sink-volume", "sink0", "50%"})
	if abort || params["device"] != "sink0" || params["volume"] != 0.5 {
		t.Fatalf("sink-volume percent params = %v abort=%v", params, abort)
	}
	params, abort = buildRPCParams("Audio.SourceVolume", []string{"source-volume", "source0", "-0.1"})
	if abort || params["delta"] != -0.1 {
		t.Fatalf("source-volume delta params = %v abort=%v", params, abort)
	}
	params, abort = buildRPCParams("Audio.StreamMute", []string{"stream-mute", "7", "1", "record"})
	if abort || params["index"] != uint64(7) || params["muted"] != true || params["kind"] != "record" {
		t.Fatalf("stream-mute params = %v abort=%v", params, abort)
	}
	_, abort = buildRPCParams("Audio.StreamVolume", []string{"stream-volume", "nope", "0.5"})
	if !abort {
		t.Fatal("invalid stream index must abort before RPC")
	}
}

func TestBuildRPCParamsUnknownMethodEmptyParams(t *testing.T) {
	params, abort := buildRPCParams("Window.DefinitelyNotReal", []string{"x"})
	if abort || len(params) != 0 {
		t.Fatalf("unknown method: params=%v abort=%v", params, abort)
	}
}
