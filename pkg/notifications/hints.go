package notifications

import (
	"github.com/godbus/dbus/v5"
)

func hintString(value dbus.Variant) (string, bool) {
	result, ok := value.Value().(string)
	return result, ok
}

func hintBool(value dbus.Variant) (bool, bool) {
	result, ok := value.Value().(bool)
	return result, ok
}

func hintUint8(value dbus.Variant) (uint8, bool) {
	switch result := value.Value().(type) {
	case uint8:
		return result, true
	case int32:
		if result >= 0 && result <= 255 {
			return uint8(result), true
		}
	}
	return 0, false
}
