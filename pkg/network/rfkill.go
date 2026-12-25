package network

import (
	"bytes"
	"context"
	"encoding/binary"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
)

type rfkillBackend struct {
	sysfsRoot string
	devPath   string
}

func newRfkillBackend() *rfkillBackend {
	return &rfkillBackend{sysfsRoot: "/sys/class/rfkill", devPath: "/dev/rfkill"}
}

func (b *rfkillBackend) Name() string { return BackendRfkill }

var rfkillKinds = map[int]string{
	1: "wifi",
	2: "bluetooth",
	3: "uwb",
	4: "wimax",
	5: "wwan",
	6: "gps",
	7: "fm",
	8: "nfc",
}

func (b *rfkillBackend) Radios(ctx context.Context) ([]Radio, error) {
	entries, err := os.ReadDir(b.sysfsRoot)
	if err != nil {
		return nil, err
	}
	var out []Radio
	for _, e := range entries {
		if !e.IsDir() {
			continue
		}
		dir := filepath.Join(b.sysfsRoot, e.Name())
		typ := readIntFile(filepath.Join(dir, "type"))
		kind := rfkillKinds[typ]
		if kind == "" {
			kind = "unknown"
		}
		soft := readIntFile(filepath.Join(dir, "soft")) != 0
		hard := readIntFile(filepath.Join(dir, "hard")) != 0
		name := readStringFile(filepath.Join(dir, "name"))
		out = append(out, Radio{
			ID:      e.Name(),
			Kind:    kind,
			Name:    name,
			Device:  name,
			Powered: !(soft || hard),
			Hard:    hard,
			Backend: BackendRfkill,
		})
	}
	sort.Slice(out, func(i, j int) bool { return out[i].ID < out[j].ID })
	return out, nil
}

func (b *rfkillBackend) Probe(ctx context.Context) error {
	_, err := b.Radios(ctx)
	return err
}

func readIntFile(path string) int {
	data, err := os.ReadFile(path)
	if err != nil {
		return 0
	}
	v, _ := strconv.Atoi(strings.TrimSpace(string(data)))
	return v
}

func readStringFile(path string) string {
	data, err := os.ReadFile(path)
	if err != nil {
		return ""
	}
	return strings.TrimSpace(string(data))
}

func (b *rfkillBackend) SetRadioPower(ctx context.Context, radio Radio, powered bool) error {
	if radio.Backend != "" && radio.Backend != BackendRfkill {
		return fmt.Errorf("%w: radio %s is controlled by %s", ErrUnsupported, radio.ID, radio.Backend)
	}
	idx, err := rfkillIndex(radio.ID)
	if err != nil {
		return err
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	f, err := os.OpenFile(b.devPath, os.O_WRONLY, 0)
	if err != nil {
		return fmt.Errorf("%w: open %s: %v", ErrPermission, b.devPath, err)
	}
	defer f.Close()
	typ := rfkillTypeForKind(radio.Kind)
	soft := byte(0)
	if !powered {
		soft = 1
	}
	var buf bytes.Buffer
	_ = binary.Write(&buf, binary.LittleEndian, uint32(idx))
	buf.WriteByte(byte(typ))
	buf.WriteByte(2)
	buf.WriteByte(soft)
	buf.WriteByte(0)
	if _, err := f.Write(buf.Bytes()); err != nil {
		return fmt.Errorf("%w: write %s: %v", ErrPermission, b.devPath, err)
	}
	return nil
}

func rfkillIndex(id string) (int, error) {
	s := strings.TrimPrefix(id, "rfkill")
	n, err := strconv.Atoi(s)
	if err != nil {
		return 0, fmt.Errorf("%w: invalid rfkill id %q", ErrNotFound, id)
	}
	return n, nil
}

func rfkillTypeForKind(kind string) int {
	for k, v := range rfkillKinds {
		if v == kind {
			return k
		}
	}
	return 0
}
