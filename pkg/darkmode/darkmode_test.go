package darkmode

import "testing"

func TestDarkModeRoundTrip(t *testing.T) {
	original, err := IsDarkMode()
	if err != nil {
		t.Skipf("gsettings unavailable: %v", err)
	}

	if err := SetDarkMode(!original); err != nil {
		t.Fatalf("SetDarkMode(%v) failed: %v", !original, err)
	}
	toggled, err := IsDarkMode()
	if err != nil {
		t.Fatalf("IsDarkMode after toggle failed: %v", err)
	}
	if toggled == original {
		t.Fatalf("expected dark mode to be %v after set, got %v", !original, toggled)
	}

	if err := SetDarkMode(original); err != nil {
		t.Fatalf("restore SetDarkMode(%v) failed: %v", original, err)
	}
	restored, err := IsDarkMode()
	if err != nil {
		t.Fatalf("IsDarkMode after restore failed: %v", err)
	}
	if restored != original {
		t.Fatalf("expected dark mode restored to %v, got %v", original, restored)
	}
}
