//go:build !linux

package transport

import (
	"fmt"
	"net"
)

// VerifyPeerUID is a no-op peer check for platforms without SO_PEERCRED.
func VerifyPeerUID(conn net.Conn) error {
	if _, ok := conn.(*net.UnixConn); !ok {
		return fmt.Errorf("connection is not a unix socket")
	}
	return nil
}
