package bluetooth

import (
	"context"
	"testing"
	"time"

	"github.com/godbus/dbus/v5"
)

func TestAgentRequestPinCodeFlow(t *testing.T) {
	svc := NewService(&Options{Backend: singleAdapterFake()})
	agent := &bluetoothAgent{handler: svc}
	type result struct {
		pin string
		err *dbus.Error
	}
	done := make(chan result, 1)
	go func() {
		pin, derr := agent.RequestPinCode(dbus.ObjectPath(testPath))
		done <- result{pin: pin, err: derr}
	}()
	prompt := waitForPending(t, svc, "pin-code-request")
	if err := svc.PairingReply(context.Background(), ReplyRequest{ID: prompt.ID, Pincode: "4242"}); err != nil {
		t.Fatalf("reply: %v", err)
	}
	select {
	case r := <-done:
		if r.err != nil || r.pin != "4242" {
			t.Fatalf("agent result: pin=%q err=%v", r.pin, r.err)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for agent pin")
	}
}

func TestAgentCancel(t *testing.T) {
	svc := NewService(&Options{Backend: singleAdapterFake()})
	agent := &bluetoothAgent{handler: svc}
	done := make(chan *dbus.Error, 1)
	go func() {
		done <- agent.RequestConfirmation(dbus.ObjectPath(testPath), 123456)
	}()
	_ = waitForPending(t, svc, "confirm-passkey")
	if derr := agent.Cancel(); derr != nil {
		t.Fatalf("Cancel derr: %v", derr)
	}
	select {
	case derr := <-done:
		if derr == nil || derr.Name != "org.bluez.Error.Canceled" {
			t.Fatalf("want Canceled, got %v", derr)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for canceled confirmation")
	}
	pending, err := svc.PairingPending(context.Background())
	if err != nil || len(pending) != 0 {
		t.Fatalf("pending after cancel: err=%v pending=%+v", err, pending)
	}
}

func TestAgentDisplayReuse(t *testing.T) {
	svc := NewService(&Options{Backend: singleAdapterFake()})
	agent := &bluetoothAgent{handler: svc}
	path := dbus.ObjectPath(testPath)
	if derr := agent.DisplayPasskey(path, 123456, 1); derr != nil {
		t.Fatalf("DisplayPasskey: %v", derr)
	}
	first := waitForPending(t, svc, "passkey-display")
	if derr := agent.DisplayPasskey(path, 123456, 2); derr != nil {
		t.Fatalf("DisplayPasskey update: %v", derr)
	}
	pending, err := svc.PairingPending(context.Background())
	if err != nil {
		t.Fatalf("pending: %v", err)
	}
	if len(pending) != 1 || pending[0].ID != first.ID {
		t.Fatalf("display reuse should keep one prompt with same id: %+v want id %q", pending, first.ID)
	}
	if pending[0].Entered != 2 || pending[0].Passkey == nil || *pending[0].Passkey != 123456 {
		t.Fatalf("display update: %+v", pending[0])
	}
	if err := svc.PairingReply(context.Background(), ReplyRequest{ID: first.ID, Passkey: u32Ptr(1)}); err == nil {
		t.Fatal("display-only reply should fail")
	}
	if err := svc.PairingCancel(context.Background(), first.ID); err != nil {
		t.Fatalf("cancel display: %v", err)
	}
}
