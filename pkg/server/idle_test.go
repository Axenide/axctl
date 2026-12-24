package server

import (
	"errors"
	"syscall"
	"testing"
)

func TestExtractAppNamePrefersApplicationName(t *testing.T) {
	block := "\tProperties:\n\t\tapplication.name = \"Firefox\"\n\t\tapplication.process.binary = \"firefox\"\n\tmedia.name = \"x\"\n"
	if got := extractAppName(block); got != "Firefox" {
		t.Fatalf("got %q, want Firefox", got)
	}
}

func TestExtractAppNameFallsBackToBinaryThenMedia(t *testing.T) {
	bin := "\tProperties:\n\t\tapplication.process.binary = \"mpv\"\n"
	if got := extractAppName(bin); got != "mpv" {
		t.Fatalf("binary fallback: got %q, want mpv", got)
	}
	media := "\tProperties:\n\t\tmedia.name = \"Video\"\n"
	if got := extractAppName(media); got != "Video" {
		t.Fatalf("media fallback: got %q, want Video", got)
	}
	noProps := "\tapplication.name = \"Nope\"\n"
	if got := extractAppName(noProps); got != "" {
		t.Fatalf("without Properties header: got %q, want empty", got)
	}
}

func TestSinkInputCountsSkipsCorkedAndMuted(t *testing.T) {
	if sinkInputCounts("\tCorked: yes\n") {
		t.Fatal("corked sink input must not count")
	}
	if sinkInputCounts("\tMute: YES\n") {
		t.Fatal("muted sink input must not count")
	}
	if !sinkInputCounts("\tCorked: no\n\tMute: no\n") {
		t.Fatal("live sink input must count")
	}
}

func TestIsBlacklistedSubstringCaseInsensitive(t *testing.T) {
	blacklist := []string{"pipewire"}
	if !isBlacklisted("PipeWire-Pulse", blacklist) {
		t.Fatal("expected blacklisted match")
	}
	if isBlacklisted("firefox", blacklist) {
		t.Fatal("firefox must not be blacklisted")
	}
}

func TestCheckMediaAppsCountsDistinctNonBlacklisted(t *testing.T) {
	orig := runPactlListSinkInputs
	defer func() { runPactlListSinkInputs = orig }()
	runPactlListSinkInputs = func() ([]byte, error) {
		return []byte("Sink Input #1\n\tProperties:\n\t\tapplication.name = \"Firefox\"\n\tMute: no\n" +
			"Sink Input #2\n\tProperties:\n\t\tapplication.name = \"Firefox\"\n" +
			"Sink Input #3\n\tProperties:\n\t\tapplication.name = \"pipewire\"\n" +
			"Sink Input #4\n\tProperties:\n\t\tapplication.name = \"mpv\"\n\tMute: yes\n"), nil
	}
	count, apps := checkMediaApps()
	if count != 1 || len(apps) != 1 || apps[0] != "Firefox" {
		t.Fatalf("count=%d apps=%v, want 1 [Firefox]", count, apps)
	}
	runPactlListSinkInputs = func() ([]byte, error) { return nil, errors.New("no pactl") }
	if count, apps := checkMediaApps(); count != 0 || apps != nil {
		t.Fatalf("pactl failure: count=%d apps=%v, want 0/nil", count, apps)
	}
}

func TestIsBrokenPipeErr(t *testing.T) {
	if !isBrokenPipeErr(syscall.EPIPE) {
		t.Fatal("EPIPE must be broken pipe")
	}
	if !isBrokenPipeErr(syscall.ECONNRESET) {
		t.Fatal("ECONNRESET must be broken pipe")
	}
	if !isBrokenPipeErr(errors.New("use of closed network connection")) {
		t.Fatal("closed-connection text must be broken pipe")
	}
	if isBrokenPipeErr(errors.New("other")) {
		t.Fatal("unrelated error must not be broken pipe")
	}
}
