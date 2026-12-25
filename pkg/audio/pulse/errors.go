// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import (
	"errors"
	"strconv"
)

// Error is an error code returned by the server.
type Error uint32

// Server error codes.
const (
	ErrAccess               Error = 1
	ErrCommand              Error = 2
	ErrInvalid              Error = 3
	ErrExist                Error = 4
	ErrNoEntity             Error = 5
	ErrConnectionRefused    Error = 6
	ErrProtocolError        Error = 7
	ErrTimeout              Error = 8
	ErrAuthKey              Error = 9
	ErrInternal             Error = 10
	ErrConnectionTerminated Error = 11
	ErrKilled               Error = 12
	ErrInvalidServer        Error = 13
	ErrModuleInitFailed     Error = 14
	ErrBadState             Error = 15
	ErrNoData               Error = 16
	ErrVersion              Error = 17
	ErrTooLarge             Error = 18
	ErrNotSupported         Error = 19
	ErrUnknown              Error = 20
	ErrNoExtension          Error = 21
	ErrObsolete             Error = 22
	ErrNotImplemented       Error = 23
	ErrForked               Error = 24
	ErrIO                   Error = 25
	ErrBusy                 Error = 26
)

var errorNames = [...]string{
	"OK", "access denied", "unknown command", "invalid argument", "entity exists", "no such entity",
	"connection refused", "protocol error", "timeout", "no authentication key", "internal error",
	"connection terminated", "entity killed", "invalid server", "module initialization failed", "bad state",
	"no data", "incompatible protocol version", "data too large", "operation not supported", "unknown error",
	"no such extension", "obsolete functionality", "missing implementation", "client forked",
	"input/output error", "device or resource busy",
}

// Error returns the server's description of the code.
func (e Error) Error() string {
	if int(e) < len(errorNames) {
		return "pulse: " + errorNames[e]
	}

	return "pulse: error " + strconv.Itoa(int(e))
}

// ErrClosed is returned after Close.
var ErrClosed = errors.New("pulse: connection closed")

// ErrDisconnected is returned after the server closed the connection or it failed.
var ErrDisconnected = errors.New("pulse: disconnected")
