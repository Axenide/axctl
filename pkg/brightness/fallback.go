package brightness

import (
	"fmt"
	"os/exec"
	"regexp"
	"strconv"
	"strings"
)

// Optional external-tool fallback. These helpers run brightnessctl/ddcutil
// only when the native sysfs/DDC-CI path has already failed, and only when
// the tool happens to be installed. Axctl must remain fully functional
// with an empty PATH; the tests pin that guarantee.

// Command seams for tests: production runs the real tools when present.
var (
	commandOutput = func(name string, args ...string) ([]byte, error) {
		return exec.Command(name, args...).Output()
	}
	commandRun = func(name string, args ...string) error {
		return exec.Command(name, args...).Run()
	}
	lookPath = exec.LookPath
)

func toolAvailable(name string) bool {
	_, err := lookPath(name)
	return err == nil
}

// ddcVCPRe parses the current/max brightness fields emitted by
// `ddcutil getvcp 10`.
var ddcVCPRe = regexp.MustCompile(`current\s+value\s*=\s*(\d+).*?max\s+value\s*=\s*(\d+)`)

func parseVCPGet(out string) (current, max float64, ok bool) {
	m := ddcVCPRe.FindStringSubmatch(out)
	if len(m) < 3 {
		return 0, 0, false
	}
	cur, err1 := strconv.ParseFloat(m[1], 64)
	mx, err2 := strconv.ParseFloat(m[2], 64)
	if err1 != nil || err2 != nil || mx <= 0 {
		return 0, 0, false
	}
	return cur / mx, mx, true
}

func parseDDCDetect(out string) []Device {
	var devices []Device
	var current *Device
	flush := func() {
		if current != nil && current.Bus != "" {
			devices = append(devices, *current)
		}
		current = nil
	}
	for _, raw := range strings.Split(out, "\n") {
		line := strings.TrimSpace(raw)
		if strings.HasPrefix(line, "Display ") {
			flush()
			current = &Device{Kind: KindDDC}
			continue
		}
		if current == nil {
			continue
		}
		if strings.HasPrefix(line, "I2C bus:") {
			idx := strings.LastIndex(line, "/dev/i2c-")
			if idx >= 0 {
				fields := strings.Fields(line[idx+len("/dev/i2c-"):])
				if len(fields) > 0 {
					current.Bus = fields[0]
					current.Name = "ddc-" + current.Bus
					current.Key = "ddc-" + current.Bus
				}
			}
		}
		if strings.HasPrefix(line, "Monitor:") {
			current.Model = strings.TrimSpace(strings.TrimPrefix(line, "Monitor:"))
		}
	}
	flush()
	return devices
}

func fallbackEnumerateDDC() ([]Device, error) {
	out, err := commandOutput("ddcutil", "detect", "--brief")
	if err != nil {
		return nil, err
	}
	return parseDDCDetect(string(out)), nil
}

func fallbackReadDDC(bus string) (float64, error) {
	if !toolAvailable("ddcutil") {
		return 0, fmt.Errorf("ddcutil not available")
	}
	out, err := commandOutput("ddcutil", "-b", bus, "getvcp", "10")
	if err != nil {
		return 0, err
	}
	v, _, ok := parseVCPGet(string(out))
	if !ok {
		return 0, fmt.Errorf("could not parse ddcutil getvcp output")
	}
	return v, nil
}

func fallbackApplyDDC(bus string, pct int) error {
	if !toolAvailable("ddcutil") {
		return fmt.Errorf("ddcutil not available")
	}
	if pct < 0 {
		pct = 0
	}
	if pct > 100 {
		pct = 100
	}
	return commandRun("ddcutil", "-b", bus, "setvcp", "10", strconv.Itoa(pct))
}

func fallbackReadBacklight(kernelDevice string) (float64, error) {
	if !toolAvailable("brightnessctl") {
		return 0, fmt.Errorf("brightnessctl not available")
	}
	args := []string{}
	if kernelDevice != "" {
		args = append(args, "-d", kernelDevice)
	}
	curOut, err := commandOutput("brightnessctl", append(args, "g")...)
	if err != nil {
		return 0, err
	}
	maxOut, err := commandOutput("brightnessctl", append(args, "m")...)
	if err != nil {
		return 0, err
	}
	cur, err1 := strconv.ParseFloat(strings.TrimSpace(string(curOut)), 64)
	max, err2 := strconv.ParseFloat(strings.TrimSpace(string(maxOut)), 64)
	if err1 != nil || err2 != nil || max <= 0 {
		return 0, fmt.Errorf("brightnessctl returned invalid numbers")
	}
	return clamp01(cur / max), nil
}

func fallbackApplyBacklight(kernelDevice string, value float64) error {
	if !toolAvailable("brightnessctl") {
		return fmt.Errorf("brightnessctl not available")
	}
	pct := int(clamp01(value)*100 + 0.5)
	if pct < 1 {
		pct = 1
	}
	if pct > 100 {
		pct = 100
	}
	args := []string{}
	if kernelDevice != "" {
		args = append(args, "-d", kernelDevice)
	}
	args = append(args, "--class", "backlight", "s", fmt.Sprintf("%d%%", pct), "--quiet")
	return commandRun("brightnessctl", args...)
}
