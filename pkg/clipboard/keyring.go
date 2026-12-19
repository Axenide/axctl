package clipboard

import (
	"context"
	"crypto/rand"
	"errors"
	"os"
	"strings"

	"github.com/godbus/dbus/v5"
)

const (
	secretService = "org.freedesktop.secrets"
	secretRoot    = dbus.ObjectPath("/org/freedesktop/secrets")
	secretAPI     = "org.freedesktop.Secret."
	secretSize    = 32
	secretMIME    = "application/octet-stream"
)

var (
	ErrKeyringUnavailable = errors.New("desktop keyring unavailable")
	ErrKeyringLocked      = errors.New("desktop keyring locked")
	ErrSecretKeyNotFound  = errors.New("clipboard secret key not found")
	ErrSecretKeyInvalid   = errors.New("invalid or ambiguous clipboard secret key")
	secretKeyAccess       = make(chan struct{}, 1)
)

type keyringSecret struct {
	Session     dbus.ObjectPath
	Parameters  []byte
	Value       []byte
	ContentType string
}

func secretKeyAttributes() map[string]string {
	return map[string]string{"application": "axctl", "purpose": "clipboard-history-key-v1"}
}

// SecretKey reads the clipboard history key without prompting or unlocking.
func SecretKey(ctx context.Context, allowCreate bool) ([]byte, error) {
	select {
	case secretKeyAccess <- struct{}{}:
		defer func() { <-secretKeyAccess }()
	case <-ctx.Done():
		return nil, ctx.Err()
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}

	address := os.Getenv("DBUS_SESSION_BUS_ADDRESS")
	if address == "" {
		if runtimeDir := os.Getenv("XDG_RUNTIME_DIR"); strings.HasPrefix(runtimeDir, "/") && !strings.ContainsAny(runtimeDir, ",;") {
			address = "unix:path=" + strings.TrimRight(runtimeDir, "/") + "/bus"
		}
	}
	for _, candidate := range strings.Split(address, ";") {
		if !strings.HasPrefix(candidate, "unix:") {
			return nil, ErrKeyringUnavailable
		}
	}
	conn, err := dbus.Connect(address, dbus.WithContext(ctx))
	if err != nil {
		return nil, safeKeyringError(ctx, err)
	}
	defer conn.Close()

	var owner string
	if err := conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", 0, secretService).Store(&owner); err != nil {
		return nil, safeKeyringError(ctx, err)
	}
	if !strings.HasPrefix(owner, ":") {
		return nil, ErrKeyringUnavailable
	}
	var uid uint32
	if err := conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetConnectionUnixUser", 0, owner).Store(&uid); err != nil {
		return nil, safeKeyringError(ctx, err)
	}
	if uid != uint32(os.Getuid()) {
		return nil, ErrKeyringUnavailable
	}

	ring := keyringSession{ctx: ctx, conn: conn, owner: owner}
	item, err := ring.find()
	switch {
	case err == nil:
	case errors.Is(err, ErrSecretKeyNotFound) && allowCreate:
	default:
		return nil, err
	}

	var output dbus.Variant
	if err := ring.call(secretRoot, "Service.OpenSession", "plain", dbus.MakeVariant("")).Store(&output, &ring.session); err != nil {
		return nil, safeKeyringError(ctx, err)
	}
	if !validSecretPath(ring.session) || output.Value() != "" {
		return nil, ErrKeyringUnavailable
	}
	defer ring.call(ring.session, "Session.Close")

	if item == "" {
		item, err = ring.create()
		if err != nil {
			return nil, err
		}
	}
	var secret keyringSecret
	if err := ring.call(item, "Item.GetSecret", ring.session).Store(&secret); err != nil {
		return nil, safeKeyringError(ctx, err)
	}
	if secret.Session != ring.session || len(secret.Parameters) != 0 || len(secret.Value) != secretSize || secret.ContentType != secretMIME {
		clear(secret.Value)
		return nil, ErrSecretKeyInvalid
	}
	return secret.Value, nil
}

type keyringSession struct {
	ctx     context.Context
	conn    *dbus.Conn
	owner   string
	session dbus.ObjectPath
}

func (r keyringSession) call(path dbus.ObjectPath, method string, args ...any) *dbus.Call {
	return r.conn.Object(r.owner, path).CallWithContext(r.ctx, secretAPI+method, dbus.FlagNoAutoStart, args...)
}

func (r keyringSession) find() (dbus.ObjectPath, error) {
	var unlocked, locked []dbus.ObjectPath
	if err := r.call(secretRoot, "Service.SearchItems", secretKeyAttributes()).Store(&unlocked, &locked); err != nil {
		return "", safeKeyringError(r.ctx, err)
	}
	for _, paths := range [][]dbus.ObjectPath{unlocked, locked} {
		for _, item := range paths {
			if !validSecretPath(item) {
				return "", ErrSecretKeyInvalid
			}
		}
	}
	if len(unlocked)+len(locked) > 1 {
		return "", ErrSecretKeyInvalid
	}
	if len(locked) != 0 {
		return "", ErrKeyringLocked
	}
	if len(unlocked) == 1 {
		return unlocked[0], nil
	}
	return "", ErrSecretKeyNotFound
}

func (r keyringSession) create() (dbus.ObjectPath, error) {
	var collection dbus.ObjectPath
	if err := r.call(secretRoot, "Service.ReadAlias", "default").Store(&collection); err != nil {
		return "", safeKeyringError(r.ctx, err)
	}
	if !validSecretPath(collection) {
		return "", ErrKeyringUnavailable
	}
	var state dbus.Variant
	if err := r.conn.Object(r.owner, collection).CallWithContext(r.ctx, "org.freedesktop.DBus.Properties.Get", dbus.FlagNoAutoStart, secretAPI+"Collection", "Locked").Store(&state); err != nil {
		return "", safeKeyringError(r.ctx, err)
	}
	locked, ok := state.Value().(bool)
	if !ok {
		return "", ErrKeyringUnavailable
	}
	if locked {
		return "", ErrKeyringLocked
	}
	if item, err := r.find(); !errors.Is(err, ErrSecretKeyNotFound) {
		return item, err
	}

	value := make([]byte, secretSize)
	defer clear(value)
	if _, err := rand.Read(value); err != nil {
		return "", ErrKeyringUnavailable
	}
	properties := map[string]dbus.Variant{
		secretAPI + "Item.Label":      dbus.MakeVariant("axctl clipboard history key"),
		secretAPI + "Item.Attributes": dbus.MakeVariant(secretKeyAttributes()),
	}
	var item, prompt dbus.ObjectPath
	secret := keyringSecret{Session: r.session, Value: value, ContentType: secretMIME}
	if err := r.call(collection, "Collection.CreateItem", properties, secret, false).Store(&item, &prompt); err != nil {
		return "", safeKeyringError(r.ctx, err)
	}
	if validSecretPath(prompt) {
		return "", ErrKeyringLocked
	}
	if prompt != "/" || !validSecretPath(item) {
		return "", ErrKeyringUnavailable
	}
	found, err := r.find()
	if err != nil {
		return "", err
	}
	if found != item {
		return "", ErrSecretKeyInvalid
	}
	return found, nil
}

func validSecretPath(path dbus.ObjectPath) bool {
	return path != "/" && path.IsValid()
}

func safeKeyringError(ctx context.Context, err error) error {
	if ctx.Err() != nil {
		return ctx.Err()
	}
	var remote dbus.Error
	if errors.As(err, &remote) && remote.Name == secretAPI+"Error.IsLocked" {
		return ErrKeyringLocked
	}
	return ErrKeyringUnavailable
}
