package mpris

import (
	"fmt"
	"math"
	"reflect"

	"github.com/godbus/dbus/v5"
)

var metadataAliases = map[string]string{
	"album":          "xesam:album",
	"albumArtist":    "xesam:albumArtist",
	"artUrl":         "mpris:artUrl",
	"artist":         "xesam:artist",
	"comment":        "xesam:comment",
	"composer":       "xesam:composer",
	"contentCreated": "xesam:contentCreated",
	"discNumber":     "xesam:discNumber",
	"genre":          "xesam:genre",
	"length":         "mpris:length",
	"title":          "xesam:title",
	"trackid":        "mpris:trackid",
	"trackNumber":    "xesam:trackNumber",
	"url":            "xesam:url",
}

func (p endpoint) metadata(key string) (any, error) {
	metadata, err := property[map[string]dbus.Variant](p, "Metadata")
	if err != nil {
		return nil, err
	}
	if key == "" {
		return jsonValue(metadata)
	}
	value, ok := metadata[key]
	if !ok {
		if alias, exists := metadataAliases[key]; exists {
			value, ok = metadata[alias]
		}
	}
	if !ok {
		return nil, fmt.Errorf("%w: metadata key %q not found", ErrUnsupported, key)
	}
	return jsonValue(value)
}

func jsonValue(value any) (any, error) {
	switch v := value.(type) {
	case nil:
		return nil, nil
	case dbus.Variant:
		return jsonValue(v.Value())
	case dbus.ObjectPath:
		return string(v), nil
	case dbus.Signature:
		return v.String(), nil
	case float64:
		if math.IsNaN(v) || math.IsInf(v, 0) {
			return nil, fmt.Errorf("MPRIS metadata contains non-finite number %v", v)
		}
		return v, nil
	}
	v := reflect.ValueOf(value)
	switch v.Kind() {
	case reflect.Map:
		result := make(map[string]any, v.Len())
		iter := v.MapRange()
		for iter.Next() {
			item, err := jsonValue(iter.Value().Interface())
			if err != nil {
				return nil, err
			}
			result[fmt.Sprint(iter.Key().Interface())] = item
		}
		return result, nil
	case reflect.Slice, reflect.Array:
		result := make([]any, v.Len())
		for i := range result {
			item, err := jsonValue(v.Index(i).Interface())
			if err != nil {
				return nil, err
			}
			result[i] = item
		}
		return result, nil
	default:
		return value, nil
	}
}
