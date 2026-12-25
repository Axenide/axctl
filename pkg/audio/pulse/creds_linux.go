// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import (
	"net"
	"os"
	"syscall"
)

func writeWithCredentials(c net.Conn, b []byte) error {
	u, ok := c.(*net.UnixConn)
	if !ok {
		_, err := c.Write(b)

		return err
	}

	oob := syscall.UnixCredentials(&syscall.Ucred{Pid: int32(os.Getpid()), Uid: uint32(os.Getuid()), Gid: uint32(os.Getgid())})

	n, _, err := u.WriteMsgUnix(b, oob, nil)
	if err == nil && n < len(b) {
		_, err = u.Write(b[n:])
	}

	return err
}
