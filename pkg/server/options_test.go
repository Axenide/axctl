package server

import (
	"path/filepath"
	"testing"

	"axctl/pkg/ipc"
	"axctl/pkg/ipc/mock"
)

func TestNewWithOptionsInjectsDependencies(t *testing.T) {
	media := &fakeMediaClient{players: []string{"vlc"}}
	srv := NewWithOptions(mock.NewCompositor().Bundle(), filepath.Join(t.TempDir(), "s.sock"), &Options{
		DisableIdle: true,
		Media:       media,
	})
	defer srv.Close()
	if srv.idleMgr != nil {
		t.Fatal("DisableIdle must leave idle manager nil")
	}
	if srv.media != media {
		t.Fatal("injected media client not used")
	}
	if got, err := srv.handleMedia("List", nil); err != nil || got == nil {
		t.Fatalf("injected media not usable: got=%v err=%v", got, err)
	}
}

func TestNewWithOptionsNilEqualsNewDefaults(t *testing.T) {
	srv := NewWithOptions(ipc.Bundle{}, filepath.Join(t.TempDir(), "s.sock"), nil)
	defer srv.Close()
	if !srv.bundle.IsZero() {
		t.Fatal("zero bundle must be preserved")
	}
	if srv.cache == nil || srv.cfgState == nil || srv.clients == nil {
		t.Fatal("default construction must initialize core state")
	}
}
