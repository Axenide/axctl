package brightness

import (
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
)

// backlightBackend controls internal panels directly through sysfs. The
// brightnessctl fallback only runs when the sysfs operation itself fails
// (for example a driver exposing an unusual attribute layout); it is never
// required to exist.
type backlightBackend struct {
	root string
}

func newBacklightBackend(root string) *backlightBackend {
	return &backlightBackend{root: root}
}

func (b *backlightBackend) kind() string { return KindBacklight }

func kernelBacklightName(d Device) string {
	return strings.TrimPrefix(d.Name, "backlight-")
}

func (b *backlightBackend) enumerate() ([]Device, error) {
	entries, err := os.ReadDir(b.root)
	if err != nil {
		if os.IsNotExist(err) {
			return []Device{}, nil
		}
		return nil, err
	}
	names := []string{}
	for _, e := range entries {
		if !e.IsDir() {
			continue
		}
		dir := filepath.Join(b.root, e.Name())
		if _, err := os.Stat(filepath.Join(dir, "brightness")); err != nil {
			continue
		}
		if _, err := os.Stat(filepath.Join(dir, "max_brightness")); err != nil {
			continue
		}
		names = append(names, e.Name())
	}
	sort.Strings(names)
	out := make([]Device, 0, len(names))
	for _, name := range names {
		out = append(out, Device{
			Name: "backlight-" + name,
			Key:  "backlight",
			Kind: KindBacklight,
		})
	}
	return out, nil
}

func (b *backlightBackend) readAttr(d Device, attr string) (int, error) {
	raw, err := os.ReadFile(filepath.Join(b.root, kernelBacklightName(d), attr))
	if err != nil {
		return 0, err
	}
	return strconv.Atoi(strings.TrimSpace(string(raw)))
}

func (b *backlightBackend) read(d Device) (float64, error) {
	max, err := b.readAttr(d, "max_brightness")
	if err != nil {
		if fb, ferr := fallbackReadBacklight(kernelBacklightName(d)); ferr == nil {
			return fb, nil
		}
		return 0, err
	}
	cur, err := b.readAttr(d, "brightness")
	if err != nil {
		if fb, ferr := fallbackReadBacklight(kernelBacklightName(d)); ferr == nil {
			return fb, nil
		}
		return 0, err
	}
	if max <= 0 {
		return 0, fmt.Errorf("backlight %q reports invalid max_brightness %d", d.Name, max)
	}
	return clamp01(float64(cur) / float64(max)), nil
}

func (b *backlightBackend) apply(d Device, value float64) error {
	max, err := b.readAttr(d, "max_brightness")
	if err != nil || max <= 0 {
		if fbErr := fallbackApplyBacklight(kernelBacklightName(d), value); fbErr == nil {
			return nil
		}
		if err != nil {
			return err
		}
		return fmt.Errorf("backlight %q reports invalid max_brightness %d", d.Name, max)
	}
	raw := int(value*float64(max) + 0.5)
	// Keep the historical floor: 0% request maps to the smallest nonzero
	// step (1% of range, at least one raw unit) so panels are dimmed to
	// their minimum instead of being switched fully off.
	minRaw := (max + 99) / 100
	if minRaw < 1 {
		minRaw = 1
	}
	if raw < minRaw {
		raw = minRaw
	}
	if raw > max {
		raw = max
	}
	path := filepath.Join(b.root, kernelBacklightName(d), "brightness")
	if err := os.WriteFile(path, []byte(strconv.Itoa(raw)+"\n"), 0o644); err != nil {
		if fbErr := fallbackApplyBacklight(kernelBacklightName(d), value); fbErr == nil {
			return nil
		}
		if os.IsPermission(err) {
			return fmt.Errorf("writing %s: %w (the daemon user needs the video group for /sys/class/backlight)", path, err)
		}
		return err
	}
	return nil
}
