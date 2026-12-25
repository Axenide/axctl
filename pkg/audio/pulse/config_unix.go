// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
//go:build unix

package pulse

import (
	"os"
	"strconv"
	"syscall"
)

func ownedRuntimeDir(dir string) bool {
	fi, err := os.Stat(dir)
	if err != nil {
		return true
	}

	st, ok := fi.Sys().(*syscall.Stat_t)

	return !ok || int(st.Uid) == os.Getuid()
}

func userRuntimeSocket() string {
	if os.Getenv("XDG_RUNTIME_DIR") != "" {
		return ""
	}

	return "/run/user/" + strconv.Itoa(os.Getuid()) + "/pulse/native"
}
