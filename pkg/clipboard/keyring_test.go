package clipboard

import (
	"bufio"
	"bytes"
	"context"
	"errors"
	"maps"
	"os/exec"
	"sync"
	"testing"
	"time"

	"github.com/godbus/dbus/v5"
)

const (
	mockCollection = dbus.ObjectPath("/org/freedesktop/secrets/collection/test")
	mockItem       = mockCollection + "/1"
	mockSession    = dbus.ObjectPath("/org/freedesktop/secrets/session/test")
)

type mockKeyring struct {
	mu        sync.Mutex
	key       []byte
	creates   int
	locks     int
	locked    bool
	duplicate bool
	readError bool
}

func (m *mockKeyring) OpenSession(algorithm string, input dbus.Variant) (dbus.Variant, dbus.ObjectPath, *dbus.Error) {
	if algorithm != "plain" || input.Value() != "" {
		return dbus.MakeVariant(""), "/", dbus.MakeFailedError(errors.New("bad plain session request"))
	}
	return dbus.MakeVariant(""), mockSession, nil
}

func (m *mockKeyring) SearchItems(attrs map[string]string) ([]dbus.ObjectPath, []dbus.ObjectPath, *dbus.Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if !maps.Equal(attrs, secretKeyAttributes()) {
		return nil, nil, dbus.MakeFailedError(errors.New("wrong attributes"))
	}
	if m.duplicate {
		return []dbus.ObjectPath{mockItem}, []dbus.ObjectPath{mockCollection + "/2"}, nil
	}
	if m.key == nil {
		return nil, nil, nil
	}
	if m.locked {
		return nil, []dbus.ObjectPath{mockItem}, nil
	}
	return []dbus.ObjectPath{mockItem}, nil, nil
}

func (m *mockKeyring) ReadAlias(alias string) (dbus.ObjectPath, *dbus.Error) {
	if alias != "default" {
		return "/", dbus.MakeFailedError(errors.New("wrong alias"))
	}
	return mockCollection, nil
}

func (m *mockKeyring) Get(iface, name string) (dbus.Variant, *dbus.Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if iface != secretAPI+"Collection" || name != "Locked" {
		return dbus.MakeVariant(false), dbus.MakeFailedError(errors.New("wrong property"))
	}
	return dbus.MakeVariant(m.locked), nil
}

func (m *mockKeyring) CreateItem(props map[string]dbus.Variant, value keyringSecret, replace bool) (dbus.ObjectPath, dbus.ObjectPath, *dbus.Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.creates++
	attrs, _ := props[secretAPI+"Item.Attributes"].Value().(map[string]string)
	if replace || !maps.Equal(attrs, secretKeyAttributes()) || value.Session != mockSession ||
		len(value.Parameters) != 0 || len(value.Value) != 32 || value.ContentType != secretMIME || m.locked || m.key != nil {
		return "/", "/", dbus.MakeFailedError(errors.New("invalid creation request"))
	}
	m.key = bytes.Clone(value.Value)
	return mockItem, "/", nil
}

func (m *mockKeyring) GetSecret(session dbus.ObjectPath) (keyringSecret, *dbus.Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.readError {
		return keyringSecret{}, dbus.NewError(secretAPI+"Error.IsLocked", []any{"private error body"})
	}
	if session != mockSession || m.locked {
		return keyringSecret{}, dbus.MakeFailedError(errors.New("invalid retrieval"))
	}
	return keyringSecret{Session: mockSession, Value: bytes.Clone(m.key), ContentType: secretMIME}, nil
}

func (m *mockKeyring) Unlock([]dbus.ObjectPath) ([]dbus.ObjectPath, dbus.ObjectPath, *dbus.Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.locks++
	return nil, "/", nil
}

func (m *mockKeyring) Close() *dbus.Error { return nil }

func startMockKeyring(t *testing.T, mock *mockKeyring) {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	t.Cleanup(cancel)
	cmd := exec.CommandContext(ctx, "dbus-daemon", "--session", "--nofork", "--print-address=1")
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		cancel()
		_ = cmd.Wait()
	})
	scanner := bufio.NewScanner(stdout)
	if !scanner.Scan() {
		t.Fatalf("private test bus produced no address: %v", scanner.Err())
	}
	address := scanner.Text()
	t.Setenv("DBUS_SESSION_BUS_ADDRESS", address)
	if mock == nil {
		return
	}
	conn, err := dbus.Connect(address, dbus.WithContext(ctx))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close() })
	for _, endpoint := range []struct {
		path  dbus.ObjectPath
		iface string
	}{
		{secretRoot, secretAPI + "Service"},
		{mockCollection, secretAPI + "Collection"},
		{mockCollection, "org.freedesktop.DBus.Properties"},
		{mockItem, secretAPI + "Item"},
		{mockSession, secretAPI + "Session"},
	} {
		if err := conn.Export(mock, endpoint.path, endpoint.iface); err != nil {
			t.Fatal(err)
		}
	}
	if reply, err := conn.RequestName(secretService, dbus.NameFlagDoNotQueue); err != nil || reply != dbus.RequestNameReplyPrimaryOwner {
		t.Fatalf("request mock Secret Service name: %v, %v", reply, err)
	}
}

func callSecretKey(t *testing.T, allowCreate bool, expected error) []byte {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	key, err := SecretKey(ctx, allowCreate)
	if !errors.Is(err, expected) || (expected != nil && key != nil) {
		t.Fatalf("SecretKey(create=%t): key length %d, error %v; want %v", allowCreate, len(key), err, expected)
	}
	return key
}

func TestSecretKeyPersistsAcrossKeyringLock(t *testing.T) {
	mock := &mockKeyring{}
	startMockKeyring(t, mock)
	callSecretKey(t, false, ErrSecretKeyNotFound)
	key := callSecretKey(t, true, nil)
	if len(key) != 32 {
		t.Fatalf("unexpected key length: %d", len(key))
	}
	mock.mu.Lock()
	mock.locked = true
	mock.mu.Unlock()
	callSecretKey(t, true, ErrKeyringLocked)
	mock.mu.Lock()
	mock.locked = false
	mock.mu.Unlock()
	if !bytes.Equal(key, callSecretKey(t, false, nil)) {
		t.Fatal("unlock did not restore access to the original key")
	}
	mock.mu.Lock()
	defer mock.mu.Unlock()
	if mock.creates != 1 || mock.locks != 0 {
		t.Fatalf("unexpected create or Unlock calls: %d, %d", mock.creates, mock.locks)
	}
}

func TestSecretKeyFailsClosed(t *testing.T) {
	mock := &mockKeyring{locked: true}
	startMockKeyring(t, mock)
	callSecretKey(t, true, ErrKeyringLocked)
	mock.mu.Lock()
	mock.locked, mock.duplicate = false, true
	mock.mu.Unlock()
	callSecretKey(t, true, ErrSecretKeyInvalid)
	mock.mu.Lock()
	mock.duplicate, mock.key = false, []byte{1}
	mock.mu.Unlock()
	callSecretKey(t, true, ErrSecretKeyInvalid)
	mock.mu.Lock()
	mock.readError = true
	mock.mu.Unlock()
	callSecretKey(t, true, ErrKeyringLocked)
	mock.mu.Lock()
	defer mock.mu.Unlock()
	if mock.creates != 0 || mock.locks != 0 {
		t.Fatalf("unexpected create or Unlock calls: %d, %d", mock.creates, mock.locks)
	}
}

func TestSecretKeyServiceUnavailable(t *testing.T) {
	startMockKeyring(t, nil)
	callSecretKey(t, true, ErrKeyringUnavailable)
}
