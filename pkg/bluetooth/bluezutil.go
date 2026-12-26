package bluetooth

import (
	"errors"
	"fmt"
	"sort"
	"strings"

	"github.com/godbus/dbus/v5"
)

const (
	bluezDest          = "org.bluez"
	adapterIface       = "org.bluez.Adapter1"
	deviceIface        = "org.bluez.Device1"
	batteryIface       = "org.bluez.Battery1"
	objMgrIface        = "org.freedesktop.DBus.ObjectManager"
	propsIface         = "org.freedesktop.DBus.Properties"
	busIface           = "org.freedesktop.DBus"
	agentMgrPath       = dbus.ObjectPath("/org/bluez")
	agentMgrIface      = "org.bluez.AgentManager1"
	agentPath          = dbus.ObjectPath("/org/axctl/bluetooth/agent")
	agentIface         = "org.bluez.Agent1"
	capKeyboardDisplay = "KeyboardDisplay"
)

var agentCapabilities = []string{"DisplayOnly", "DisplayYesNo", "KeyboardOnly", "NoInputNoOutput", "KeyboardDisplay"}

func sanitizeCapability(capability string) (string, error) {
	capability = strings.TrimSpace(capability)
	if capability == "" {
		return capKeyboardDisplay, nil
	}
	for _, c := range agentCapabilities {
		if strings.EqualFold(c, capability) {
			return c, nil
		}
	}
	return "", fmt.Errorf("%w: invalid agent capability %q (valid: %s)", ErrInvalidArgument, capability, strings.Join(agentCapabilities, ", "))
}

func addressFromPath(path string) string {
	seg := lastSegment(path)
	if strings.HasPrefix(seg, "dev_") {
		return strings.ToUpper(strings.ReplaceAll(strings.TrimPrefix(seg, "dev_"), "_", ":"))
	}
	if strings.Contains(seg, ":") {
		return strings.ToUpper(seg)
	}
	return ""
}

func adapterIDFromPath(path string) string {
	parts := strings.Split(strings.Trim(path, "/"), "/")
	if len(parts) == 0 {
		return ""
	}
	last := parts[len(parts)-1]
	if strings.HasPrefix(last, "dev_") && len(parts) >= 2 {
		return parts[len(parts)-2]
	}
	return last
}

func lastSegment(path string) string {
	parts := strings.Split(strings.Trim(path, "/"), "/")
	if len(parts) == 0 {
		return ""
	}
	return parts[len(parts)-1]
}

func compositeDeviceID(adapterID, address string) string {
	return adapterID + "/" + strings.ToUpper(address)
}

func parseManagedObjects(objs map[dbus.ObjectPath]map[string]map[string]dbus.Variant) *Snapshot {
	snap := &Snapshot{Adapters: []Adapter{}, Devices: []Device{}}
	adapterIDs := map[string]string{}
	for path, ifaces := range objs {
		if props, ok := ifaces[adapterIface]; ok {
			id := adapterIDFromPath(string(path))
			if id == "" {
				continue
			}
			adapterIDs[string(path)] = id
			snap.Adapters = append(snap.Adapters, Adapter{
				ID:                  id,
				Path:                string(path),
				Address:             strings.ToUpper(propString(props, "Address")),
				AddressType:         propString(props, "AddressType"),
				Name:                propString(props, "Name"),
				Alias:               propString(props, "Alias"),
				Class:               propUint32(props, "Class"),
				Powered:             propBool(props, "Powered"),
				Discoverable:        propBool(props, "Discoverable"),
				Pairable:            propBool(props, "Pairable"),
				DiscoverableTimeout: propUint32(props, "DiscoverableTimeout"),
				PairableTimeout:     propUint32(props, "PairableTimeout"),
				Connectable:         propBool(props, "Connectable"),
				Discovering:         propBool(props, "Discovering"),
				PowerState:          propString(props, "PowerState"),
				Manufacturer:        propString(props, "Manufacturer"),
				Version:             propString(props, "Version"),
				UUIDs:               propStringSlice(props, "UUIDs"),
			})
		}
	}
	for path, ifaces := range objs {
		props, ok := ifaces[deviceIface]
		if !ok {
			continue
		}
		address := strings.ToUpper(propString(props, "Address"))
		if address == "" {
			address = addressFromPath(string(path))
		}
		adapterPath := propPathString(props, "Adapter")
		adapterID := ""
		if adapterPath != "" && adapterPath != "/" {
			if id, ok := adapterIDs[adapterPath]; ok {
				adapterID = id
			} else {
				adapterID = adapterIDFromPath(adapterPath)
			}
		}
		if adapterID == "" {
			adapterID = adapterIDFromPath(string(path))
		}
		if address == "" || adapterID == "" {
			continue
		}
		dev := Device{
			ID:               compositeDeviceID(adapterID, address),
			Address:          address,
			Adapter:          adapterID,
			Path:             string(path),
			AddressType:      propString(props, "AddressType"),
			Name:             propString(props, "Name"),
			Alias:            propString(props, "Alias"),
			Icon:             propString(props, "Icon"),
			Class:            propUint32(props, "Class"),
			Appearance:       propUint32(props, "Appearance"),
			Paired:           propBool(props, "Paired"),
			Bonded:           propBool(props, "Bonded"),
			Connected:        propBool(props, "Connected"),
			Trusted:          propBool(props, "Trusted"),
			Blocked:          propBool(props, "Blocked"),
			WakeAllowed:      propBool(props, "WakeAllowed"),
			LegacyPairing:    propBool(props, "LegacyPairing"),
			ServicesResolved: propBool(props, "ServicesResolved"),
			Connectable:      propBool(props, "Connectable"),
			UUIDs:            propStringSlice(props, "UUIDs"),
			RSSI:             propInt16Ptr(props, "RSSI"),
			TxPower:          propInt16Ptr(props, "TxPower"),
		}
		if bprops, ok := ifaces[batteryIface]; ok {
			pct := int(propUint8(bprops, "Percentage"))
			dev.BatteryPercentage = &pct
			dev.BatterySource = propString(bprops, "Source")
		}
		snap.Devices = append(snap.Devices, dev)
	}
	sortAdapters(snap.Adapters)
	sortDevices(snap.Devices)
	return snap
}

func sortAdapters(adapters []Adapter) {
	sort.Slice(adapters, func(i, j int) bool { return adapters[i].ID < adapters[j].ID })
}

func sortDevices(devices []Device) {
	sort.Slice(devices, func(i, j int) bool { return devices[i].ID < devices[j].ID })
}

func propString(m map[string]dbus.Variant, key string) string {
	v, ok := m[key]
	if !ok {
		return ""
	}
	if s, ok := v.Value().(string); ok {
		return s
	}
	return ""
}

func propBool(m map[string]dbus.Variant, key string) bool {
	v, ok := m[key]
	if !ok {
		return false
	}
	if b, ok := v.Value().(bool); ok {
		return b
	}
	return false
}

func propUint32(m map[string]dbus.Variant, key string) uint32 {
	v, ok := m[key]
	if !ok {
		return 0
	}
	return toUint32(v.Value())
}

func propUint8(m map[string]dbus.Variant, key string) uint8 {
	v, ok := m[key]
	if !ok {
		return 0
	}
	switch t := v.Value().(type) {
	case uint8:
		return t
	case uint16:
		return uint8(t)
	case uint32:
		return uint8(t)
	case int:
		return uint8(t)
	case int16:
		return uint8(t)
	}
	return 0
}

func propInt16Ptr(m map[string]dbus.Variant, key string) *int16 {
	v, ok := m[key]
	if !ok {
		return nil
	}
	var out int16
	switch t := v.Value().(type) {
	case int16:
		out = t
	case int:
		out = int16(t)
	case int32:
		out = int16(t)
	case uint16:
		out = int16(t)
	default:
		return nil
	}
	return &out
}

func propStringSlice(m map[string]dbus.Variant, key string) []string {
	out := []string{}
	v, ok := m[key]
	if !ok {
		return out
	}
	switch t := v.Value().(type) {
	case []string:
		return append(out, t...)
	case []interface{}:
		for _, item := range t {
			if s, ok := item.(string); ok {
				out = append(out, s)
			}
		}
	}
	return out
}

func propPathString(m map[string]dbus.Variant, key string) string {
	v, ok := m[key]
	if !ok {
		return ""
	}
	switch t := v.Value().(type) {
	case dbus.ObjectPath:
		return string(t)
	case string:
		return t
	}
	return ""
}

func toUint32(v any) uint32 {
	switch t := v.(type) {
	case uint32:
		return t
	case uint16:
		return uint32(t)
	case uint8:
		return uint32(t)
	case uint64:
		return uint32(t)
	case int:
		return uint32(t)
	case int32:
		return uint32(t)
	case int64:
		return uint32(t)
	}
	return 0
}

func bluezErrorParts(err error) (name, msg string, ok bool) {
	var perr *dbus.Error
	if errors.As(err, &perr) && perr != nil {
		name = perr.Name
		msg = dbusErrorMessage(perr.Body)
		return name, msg, true
	}
	var verr dbus.Error
	if errors.As(err, &verr) {
		name = verr.Name
		msg = dbusErrorMessage(verr.Body)
		return name, msg, true
	}
	return "", "", false
}

func dbusErrorMessage(body []any) string {
	if len(body) == 0 {
		return ""
	}
	if s, ok := body[0].(string); ok {
		return s
	}
	return fmt.Sprint(body[0])
}

func wrapBluez(sentinel error, name, msg string) error {
	if msg != "" {
		return fmt.Errorf("%w: %s: %s", sentinel, name, msg)
	}
	return fmt.Errorf("%w: %s", sentinel, name)
}

func mapBluezError(err error) error {
	if err == nil {
		return nil
	}
	name, msg, ok := bluezErrorParts(err)
	if !ok {
		return fmt.Errorf("bluez: %w", err)
	}
	switch name {
	case "org.bluez.Error.NotReady", "org.bluez.Error.Failed", "org.bluez.Error.ConnectionAttemptFailed", "org.bluez.Error.BREDR.ProfileUnavailable":
		return wrapBluez(ErrUnavailable, name, msg)
	case "org.bluez.Error.InProgress":
		return wrapBluez(ErrInProgress, name, msg)
	case "org.bluez.Error.DoesNotExist", "org.freedesktop.DBus.Error.UnknownObject", "org.bluez.Error.NotConnected":
		return wrapBluez(ErrNotFound, name, msg)
	case "org.bluez.Error.NotSupported":
		return wrapBluez(ErrUnsupported, name, msg)
	case "org.bluez.Error.AccessDenied", "org.bluez.Error.NotAuthorized", "org.bluez.Error.AuthenticationRejected", "org.bluez.Error.AuthenticationFailed", "org.bluez.Error.Rejected":
		return wrapBluez(ErrPermission, name, msg)
	case "org.bluez.Error.AuthenticationCanceled", "org.bluez.Error.Canceled":
		return wrapBluez(ErrCanceled, name, msg)
	case "org.bluez.Error.InvalidArguments":
		return wrapBluez(ErrInvalidArgument, name, msg)
	case "org.bluez.Error.AuthenticationTimeout":
		if msg != "" {
			return fmt.Errorf("%w: authentication timed out: %s: %s", ErrCanceled, name, msg)
		}
		return fmt.Errorf("%w: authentication timed out: %s", ErrCanceled, name)
	default:
		if msg != "" {
			return fmt.Errorf("bluez: %s: %s", name, msg)
		}
		return fmt.Errorf("bluez: %s", name)
	}
}
