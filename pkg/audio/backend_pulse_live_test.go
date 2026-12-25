package audio

import (
	"context"
	"os"
	"testing"
	"time"
)

func TestPulseLiveSnapshot(t *testing.T) {
	if os.Getenv("AXCTL_PULSE_LIVE") != "1" {
		t.Skip("set AXCTL_PULSE_LIVE=1 to test against a running PulseAudio-compatible server")
	}

	svc := NewService(nil)
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()

	snap, err := svc.Snapshot(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if snap.Server.Name == "" {
		t.Fatalf("empty server name: %+v", snap.Server)
	}
	if len(snap.Sinks) == 0 {
		t.Fatal("no sinks reported by live server")
	}
	if len(snap.Sources) == 0 {
		t.Fatal("no sources reported by live server")
	}
	foundDefault := false
	for _, d := range snap.Sinks {
		if d.Name == snap.Server.DefaultSink {
			foundDefault = true
		}
	}
	if !foundDefault {
		t.Fatalf("default sink %q not in sink list", snap.Server.DefaultSink)
	}
	t.Logf("server=%q protocol=%d pipewire=%v sinks=%d sources=%d streams=%d cards=%d",
		snap.Server.Name, snap.Server.Protocol, snap.Server.IsPipeWire,
		len(snap.Sinks), len(snap.Sources), len(snap.Streams), len(snap.Cards))
}
