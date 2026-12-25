package network

import (
	"net"

	"github.com/godbus/dbus/v5"
)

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
	}
	return 0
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

func propPath(m map[string]dbus.Variant, key string) dbus.ObjectPath {
	v, ok := m[key]
	if !ok {
		return "/"
	}
	switch t := v.Value().(type) {
	case dbus.ObjectPath:
		if t == "" {
			return "/"
		}
		return t
	case string:
		if t == "" {
			return "/"
		}
		return dbus.ObjectPath(t)
	}
	return "/"
}

func propPaths(m map[string]dbus.Variant, key string) []dbus.ObjectPath {
	v, ok := m[key]
	if !ok {
		return nil
	}
	switch t := v.Value().(type) {
	case []dbus.ObjectPath:
		return t
	case []string:
		out := make([]dbus.ObjectPath, 0, len(t))
		for _, s := range t {
			out = append(out, dbus.ObjectPath(s))
		}
		return out
	case []interface{}:
		var out []dbus.ObjectPath
		for _, item := range t {
			if p, ok := item.(dbus.ObjectPath); ok {
				out = append(out, p)
			}
		}
		return out
	}
	return nil
}

func propBytes(m map[string]dbus.Variant, key string) []byte {
	v, ok := m[key]
	if !ok {
		return nil
	}
	switch t := v.Value().(type) {
	case []byte:
		return t
	}
	return nil
}

func uint32IPv4(v uint32) string {
	return net.IPv4(byte(v>>24), byte(v>>16), byte(v>>8), byte(v)).String()
}

func nmDeviceStateName(state uint32) string {
	switch state {
	case 10:
		return "unmanaged"
	case 20:
		return "unavailable"
	case 30:
		return "disconnected"
	case 40:
		return "prepare"
	case 50:
		return "config"
	case 60:
		return "need-auth"
	case 70:
		return "ip-config"
	case 80:
		return "ip-check"
	case 90:
		return "secondaries"
	case 100:
		return "connected"
	case 110:
		return "disconnecting"
	case 120:
		return "failed"
	default:
		return "unknown"
	}
}

func nmDeviceKind(t uint32) DeviceKind {
	switch t {
	case 1:
		return KindEthernet
	case 2:
		return KindWiFi
	case 4:
		return KindBluetooth
	case 6:
		return KindBond
	case 7:
		return KindEthernet
	case 9:
		return KindBridge
	case 23:
		return KindTunnel
	case 26:
		return KindLoopback
	default:
		return inferKindByNameFallback(t)
	}
}

func inferKindByNameFallback(t uint32) DeviceKind {
	switch t {
	case 12, 13, 15, 16, 17:
		return KindTunnel
	default:
		return KindOther
	}
}
