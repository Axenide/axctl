package audio

import (
	"math"
	"testing"

	"axctl/pkg/audio/pulse"
)

func TestVolumeFractionAndScaling(t *testing.T) {
	if got := volumeFraction(pulse.CVolume{26214, 26214}); math.Abs(got-0.4) > 0.001 {
		t.Fatalf("fraction = %v, want ~0.4", got)
	}
	if got := volumeFraction(nil); got != 0 {
		t.Fatalf("empty fraction = %v", got)
	}

	got := scaleCVolume(pulse.CVolume{10000, 30000}, 0.5)
	want := pulse.CVolume{16384, 49152}
	if len(got) != len(want) {
		t.Fatalf("scaled = %v, want %v", got, want)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("scaled = %v, want %v", got, want)
		}
	}

	if got := scaleCVolume(pulse.CVolume{0, 0}, 1); got[0] != pulse.VolumeNorm || got[1] != pulse.VolumeNorm {
		t.Fatalf("zero-balance scale = %v, want VolumeNorm per channel", got)
	}

	if got := scaleCVolume(pulse.CVolume{1000}, 1e12); got[0] != pulse.VolumeMax {
		t.Fatalf("huge target = %v, want VolumeMax clamp", got[0])
	}
}
