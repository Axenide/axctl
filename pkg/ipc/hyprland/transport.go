package hyprland

import (
	"encoding/json"
	"fmt"
	"io"
	"net"
	"os"
	"strconv"
	"strings"
)

func (h *Hyprland) getSocketPath(socketName string) string {
	runtimeDir := os.Getenv("XDG_RUNTIME_DIR")
	return fmt.Sprintf("%s/hypr/%s/%s", runtimeDir, h.signature, socketName)
}

func (h *Hyprland) dispatch(cmd string) (string, error) {
	h.mu.Lock()
	defer h.mu.Unlock()

	conn, err := net.Dial("unix", h.getSocketPath(".socket.sock"))
	if err != nil {
		return "", err
	}
	defer conn.Close()

	if _, err := conn.Write([]byte(cmd)); err != nil {
		return "", err
	}

	response, err := io.ReadAll(conn)
	if err != nil {
		return "", err
	}
	resp := string(response)
	trimmed := strings.TrimSpace(resp)
	if strings.HasPrefix(trimmed, "error:") || trimmed == "unknown request" {
		return resp, fmt.Errorf("hyprland rejected request: %s", trimmed)
	}
	return resp, nil
}

func (h *Hyprland) versionInfo() (luaDispatch bool, addressWorkspaces bool) {
	h.versionMu.Lock()
	if h.versionKnown {
		lua, addr := h.useLuaDispatch, h.addressWorkspaces
		h.versionMu.Unlock()
		return lua, addr
	}
	h.versionMu.Unlock()

	resp, err := h.dispatch("j/version")
	if err != nil {
		return false, false
	}

	version, err := parseHyprlandVersion(resp)
	if err != nil {
		return false, false
	}

	luaDispatch = isHyprlandVersionAtLeast(version, 0, 55)
	// Hyprland 0.57 reworked workspace identities: workspaces gained a
	// string address and special workspaces stopped exposing a numeric id.
	addressWorkspaces = isHyprlandVersionAtLeast(version, 0, 57)

	h.versionMu.Lock()
	h.useLuaDispatch = luaDispatch
	h.addressWorkspaces = addressWorkspaces
	h.versionKnown = true
	h.versionMu.Unlock()
	return luaDispatch, addressWorkspaces
}

func (h *Hyprland) supportsLuaDispatchers() bool {
	lua, _ := h.versionInfo()
	return lua
}

func (h *Hyprland) usesAddressWorkspaces() bool {
	_, addr := h.versionInfo()
	return addr
}

// workspaceIdentity returns the canonical workspace identifier. On 0.57+
// the address is the only id every workspace has (specials lost their
// numeric id); older versions keep the numeric id.
func (h *Hyprland) workspaceIdentity(address string, id int) string {
	if h.usesAddressWorkspaces() && address != "" {
		return address
	}
	return fmt.Sprintf("%d", id)
}

// specialWorkspaceOpen reports whether the monitor JSON says a special
// workspace is open. Old Hyprland flagged it with the numeric id (-99);
// 0.57 keeps only the name and address.
func specialWorkspaceOpen(name, address string, id int) bool {
	if name == "" {
		return false
	}
	return address != "" || id != 0
}

func (h *Hyprland) dispatchVersioned(legacy, lua string) (string, error) {
	if h.supportsLuaDispatchers() {
		return h.dispatch("dispatch " + lua)
	}
	return h.dispatch("dispatch " + legacy)
}

func parseHyprlandVersion(resp string) (string, error) {
	trimmed := strings.TrimSpace(resp)
	if strings.HasPrefix(trimmed, "{") {
		var data struct {
			Version string `json:"version"`
			Tag     string `json:"tag"`
		}
		if err := json.Unmarshal([]byte(trimmed), &data); err != nil {
			return "", err
		}
		if data.Version != "" {
			return data.Version, nil
		}
		if data.Tag != "" {
			return data.Tag, nil
		}
		return "", fmt.Errorf("hyprland version response did not include version")
	}

	fields := strings.Fields(trimmed)
	for _, field := range fields {
		field = strings.TrimPrefix(field, "v")
		if _, err := parseVersionNumber(field); err == nil {
			return field, nil
		}
	}
	return "", fmt.Errorf("could not parse hyprland version from %q", trimmed)
}

func isHyprlandVersionAtLeast(version string, major, minor int) bool {
	parsed, err := parseVersionNumber(version)
	if err != nil {
		return false
	}
	if parsed.major != major {
		return parsed.major > major
	}
	return parsed.minor >= minor
}

type versionNumber struct {
	major int
	minor int
}

func parseVersionNumber(version string) (versionNumber, error) {
	clean := strings.TrimPrefix(strings.TrimSpace(version), "v")
	parts := strings.Split(clean, ".")
	if len(parts) < 2 {
		return versionNumber{}, fmt.Errorf("invalid version %q", version)
	}

	major, err := strconv.Atoi(versionDigits(parts[0]))
	if err != nil {
		return versionNumber{}, err
	}
	minor, err := strconv.Atoi(versionDigits(parts[1]))
	if err != nil {
		return versionNumber{}, err
	}
	return versionNumber{major: major, minor: minor}, nil
}

func versionDigits(value string) string {
	for i, r := range value {
		if r < '0' || r > '9' {
			return value[:i]
		}
	}
	return value
}

func hyprTarget(id string) string {
	if id == "" {
		return ""
	}
	return "address:" + id
}

func luaTargetField(id string) string {
	if id == "" {
		return ""
	}
	return fmt.Sprintf(", window = %q", hyprTarget(id))
}

func luaDirection(direction string) string {
	switch direction {
	case "l":
		return "left"
	case "r":
		return "right"
	case "u":
		return "up"
	case "d":
		return "down"
	default:
		return direction
	}
}
