package clipboard

import (
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"net"
	"strings"
	"time"

	"golang.org/x/sys/unix"
)

const serverIDStart = 0xff000000

var (
	order       = binary.NativeEndian
	errProtocol = errors.New("invalid Wayland clipboard protocol message")
)

type message struct {
	id   uint32
	op   uint16
	body []byte
}

type wire struct {
	conn *net.UnixConn
	raw  interface {
		Read(func(uintptr) bool) error
	}
	fds     []int
	control [1024]byte
}

func newWire(conn *net.UnixConn) (*wire, error) {
	raw, err := conn.SyscallConn()
	if err != nil {
		return nil, err
	}
	return &wire{conn: conn, raw: raw}, nil
}

func (w *wire) releaseFDs() {
	for _, fd := range w.fds {
		_ = unix.Close(fd)
	}
	w.fds = nil
}

func (w *wire) readFull(buf []byte) error {
	for len(buf) != 0 {
		var n, oob, flags int
		var recvErr error
		err := w.raw.Read(func(fd uintptr) bool {
			for {
				n, oob, flags, _, recvErr = unix.Recvmsg(int(fd), buf, w.control[:], unix.MSG_CMSG_CLOEXEC)
				if recvErr != unix.EINTR {
					return recvErr != unix.EAGAIN && recvErr != unix.EWOULDBLOCK
				}
			}
		})
		if err != nil {
			return err
		}
		if recvErr != nil {
			return recvErr
		}
		for ancillary := w.control[:oob]; len(ancillary) != 0; {
			header, data, rest, err := unix.ParseOneSocketControlMessage(ancillary)
			if err != nil {
				return err
			}
			if header.Level == unix.SOL_SOCKET && header.Type == unix.SCM_RIGHTS {
				fds, err := unix.ParseUnixRights(&unix.SocketControlMessage{Header: header, Data: data})
				if err != nil {
					return err
				}
				w.fds = append(w.fds, fds...)
			}
			ancillary = rest
		}
		if flags&unix.MSG_CTRUNC != 0 || len(w.fds) > 256 {
			return errProtocol
		}
		if n == 0 {
			return io.EOF
		}
		buf = buf[n:]
	}
	return nil
}

func (w *wire) read() (message, error) {
	var header [8]byte
	if err := w.readFull(header[:]); err != nil {
		return message{}, err
	}
	id, word := order.Uint32(header[:4]), order.Uint32(header[4:])
	size := int(word >> 16)
	if id == 0 || size < 8 || size%4 != 0 {
		return message{}, errProtocol
	}
	body := make([]byte, size-8)
	return message{id: id, op: uint16(word), body: body}, w.readFull(body)
}

func (w *wire) takeFD() (int, error) {
	if len(w.fds) == 0 {
		return -1, errProtocol
	}
	fd := w.fds[0]
	w.fds = w.fds[1:]
	return fd, nil
}

func (w *wire) send(deadline time.Time, id uint32, op uint16, body []byte, fd int) error {
	if err := w.conn.SetWriteDeadline(deadline); err != nil {
		return err
	}
	packet := words(id, uint32(len(body)+8)<<16|uint32(op))
	packet = append(packet, body...)
	if fd >= 0 {
		rights := unix.UnixRights(fd)
		n, oob, err := w.conn.WriteMsgUnix(packet, rights, nil)
		if err != nil {
			return err
		}
		if n <= 0 || oob != len(rights) {
			return io.ErrShortWrite
		}
		packet = packet[n:]
	}
	if len(packet) != 0 {
		n, err := w.conn.Write(packet)
		if err != nil {
			return err
		}
		if n != len(packet) {
			return io.ErrShortWrite
		}
	}
	return nil
}

func words(values ...uint32) []byte {
	b := make([]byte, 0, len(values)*4)
	for _, n := range values {
		b = order.AppendUint32(b, n)
	}
	return b
}

func appendString(b []byte, s string) []byte {
	b = order.AppendUint32(b, uint32(len(s)+1))
	b = append(b, s...)
	return append(b, make([]byte, 4-len(s)%4)...)
}

func readString(b []byte) (string, []byte, error) {
	if len(b) < 4 {
		return "", nil, errProtocol
	}
	n := order.Uint32(b)
	b = b[4:]
	if n == 0 || uint64(n) > uint64(len(b)) {
		return "", nil, errProtocol
	}
	end := (int(n) + 3) &^ 3
	if end > len(b) || b[n-1] != 0 {
		return "", nil, errProtocol
	}
	s := string(b[:n-1])
	if strings.ContainsRune(s, 0) {
		return "", nil, errProtocol
	}
	return s, b[end:], nil
}

func objectID(b []byte) (uint32, error) {
	if len(b) != 4 {
		return 0, errProtocol
	}
	return order.Uint32(b), nil
}

func displayError(b []byte) error {
	if len(b) < 8 {
		return errProtocol
	}
	text, _, err := readString(b[8:])
	if err != nil {
		return err
	}
	return fmt.Errorf("Wayland protocol error %d on object %d: %s", order.Uint32(b[4:]), order.Uint32(b), text)
}
