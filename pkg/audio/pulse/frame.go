// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import (
	"encoding/binary"
	"fmt"
	"io"
)

const (
	frameHeader    = 20
	frameMax       = 16 << 20
	controlChannel = 0xFFFFFFFF
	noTag          = 0xFFFFFFFF

	seekRelative = 0
	seekMask     = 0xFF
	seekMax      = 3
)

type frame struct {
	channel uint32
	offset  int64
	seek    uint32
	payload []byte
}

func readFrame(r io.Reader, hdr *[frameHeader]byte, buf []byte) (frame, []byte, error) {
	if _, err := io.ReadFull(r, hdr[:]); err != nil {
		return frame{}, buf, err
	}

	n := binary.BigEndian.Uint32(hdr[0:])
	f := frame{
		channel: binary.BigEndian.Uint32(hdr[4:]),
		offset:  int64(uint64(binary.BigEndian.Uint32(hdr[8:]))<<32 | uint64(binary.BigEndian.Uint32(hdr[12:]))),
	}

	flags := binary.BigEndian.Uint32(hdr[16:])

	switch {
	case n == 0 || n > frameMax:
		return frame{}, buf, fmt.Errorf("%w: frame of %d bytes", ErrProtocol, n)
	case flags&^seekMask != 0 || flags&seekMask > seekMax:
		return frame{}, buf, fmt.Errorf("%w: frame flags %#x", ErrProtocol, flags)
	case f.channel == controlChannel && flags != 0:
		return frame{}, buf, fmt.Errorf("%w: control frame flags %#x", ErrProtocol, flags)
	}

	f.seek = flags

	if cap(buf) < int(n) {
		buf = make([]byte, n)
	}

	buf = buf[:n]

	if _, err := io.ReadFull(r, buf); err != nil {
		if err == io.EOF {
			err = io.ErrUnexpectedEOF
		}

		return frame{}, buf, err
	}

	f.payload = buf

	return f, buf, nil
}

func appendFrameHeader(b []byte, n int, channel uint32, offset int64, seek uint32) []byte {
	b = binary.BigEndian.AppendUint32(b, uint32(n))
	b = binary.BigEndian.AppendUint32(b, channel)
	b = binary.BigEndian.AppendUint32(b, uint32(uint64(offset)>>32))
	b = binary.BigEndian.AppendUint32(b, uint32(offset))

	return binary.BigEndian.AppendUint32(b, seek)
}

func controlFrame(command, tag uint32, body func(*encoder)) ([]byte, error) {
	e := encoder{b: make([]byte, frameHeader, 256)}
	e.u32(command)
	e.u32(tag)

	if body != nil {
		body(&e)
	}

	if e.err != nil {
		return nil, e.err
	}

	n := len(e.b) - frameHeader
	if n > frameMax {
		return nil, fmt.Errorf("pulse: request of %d bytes", n)
	}

	appendFrameHeader(e.b[:0], n, controlChannel, 0, 0)

	return e.b, nil
}
