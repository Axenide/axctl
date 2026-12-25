// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import (
	"encoding/binary"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"
)

const (
	tagString    = 't'
	tagNull      = 'N'
	tagU32       = 'L'
	tagU8        = 'B'
	tagU64       = 'R'
	tagS64       = 'r'
	tagSpec      = 'a'
	tagArbitrary = 'x'
	tagTrue      = '1'
	tagFalse     = '0'
	tagTimeval   = 'T'
	tagUsec      = 'U'
	tagMap       = 'm'
	tagCVolume   = 'v'
	tagProplist  = 'P'
	tagVolume    = 'V'
	tagFormat    = 'f'

	propValueMax = 64 << 10
)

// ErrProtocol reports malformed data from the server.
var ErrProtocol = errors.New("pulse: protocol error")

type encoder struct {
	b   []byte
	err error
}

func (e *encoder) fail(format string, args ...any) {
	if e.err == nil {
		e.err = fmt.Errorf("pulse: "+format, args...)
	}
}

func (e *encoder) u32(v uint32) {
	e.b = binary.BigEndian.AppendUint32(append(e.b, tagU32), v)
}

func (e *encoder) u8(v uint8) {
	e.b = append(e.b, tagU8, v)
}

func (e *encoder) u64(v uint64) {
	e.b = binary.BigEndian.AppendUint64(append(e.b, tagU64), v)
}

func (e *encoder) s64(v int64) {
	e.b = binary.BigEndian.AppendUint64(append(e.b, tagS64), uint64(v))
}

func (e *encoder) usec(v uint64) {
	e.b = binary.BigEndian.AppendUint64(append(e.b, tagUsec), v)
}

func (e *encoder) volume(v Volume) {
	e.b = binary.BigEndian.AppendUint32(append(e.b, tagVolume), uint32(v))
}

func (e *encoder) boolean(v bool) {
	if v {
		e.b = append(e.b, tagTrue)
	} else {
		e.b = append(e.b, tagFalse)
	}
}

func (e *encoder) str(s string) {
	if strings.IndexByte(s, 0) >= 0 {
		e.fail("string %q contains NUL", s)

		return
	}

	e.b = append(append(append(e.b, tagString), s...), 0)
}

func (e *encoder) null() {
	e.b = append(e.b, tagNull)
}

func (e *encoder) optStr(s string) {
	if s == "" {
		e.null()
	} else {
		e.str(s)
	}
}

func (e *encoder) arbitrary(b []byte) {
	e.b = append(binary.BigEndian.AppendUint32(append(e.b, tagArbitrary), uint32(len(b))), b...)
}

func (e *encoder) sampleSpec(s SampleSpec) {
	if s.Channels < 0 || s.Channels > 0xFF || s.Rate < 0 || uint64(s.Rate) > 0xFFFFFFFF {
		e.fail("invalid sample spec %+v", s)

		return
	}

	e.b = binary.BigEndian.AppendUint32(append(e.b, tagSpec, byte(s.Format), byte(s.Channels)), uint32(s.Rate))
}

func (e *encoder) channelMap(m ChannelMap) {
	if len(m) > ChannelsMax {
		e.fail("channel map with %d channels", len(m))

		return
	}

	e.b = append(e.b, tagMap, byte(len(m)))
	for _, p := range m {
		e.b = append(e.b, byte(p))
	}
}

func (e *encoder) cvolume(v CVolume) {
	if len(v) > ChannelsMax {
		e.fail("volume with %d channels", len(v))

		return
	}

	e.b = append(e.b, tagCVolume, byte(len(v)))
	for _, x := range v {
		e.b = binary.BigEndian.AppendUint32(e.b, uint32(x))
	}
}

func validKey(k string) bool {
	if k == "" {
		return false
	}

	for i := 0; i < len(k); i++ {
		if k[i] == 0 || k[i] >= 0x80 {
			return false
		}
	}

	return true
}

func (e *encoder) proplist(p Proplist) {
	e.b = append(e.b, tagProplist)

	keys := make([]string, 0, len(p))
	for k := range p {
		keys = append(keys, k)
	}

	slices.Sort(keys)

	for _, k := range keys {
		v := p[k]
		if !validKey(k) || len(v)+1 > propValueMax {
			e.fail("invalid property %q", k)

			return
		}

		e.str(k)
		e.u32(uint32(len(v) + 1))
		e.arbitrary(append([]byte(v), 0))
	}

	e.null()
}

func (e *encoder) timeval(t time.Time) {
	us := t.UnixMicro()
	e.b = binary.BigEndian.AppendUint32(binary.BigEndian.AppendUint32(append(e.b, tagTimeval), uint32(us/1e6)), uint32(us%1e6))
}

func (e *encoder) formatInfo(f FormatInfo) {
	e.b = append(e.b, tagFormat)
	e.u8(uint8(f.Encoding))
	e.proplist(f.Properties)
}

type decoder struct {
	b   []byte
	err error
}

func (d *decoder) fail(format string, args ...any) {
	if d.err == nil {
		d.err = fmt.Errorf("%w: "+format, append([]any{ErrProtocol}, args...)...)
	}
}

func (d *decoder) tag(t byte) bool {
	if d.err != nil {
		return false
	}

	if len(d.b) == 0 {
		d.fail("missing %q", t)

		return false
	}

	if d.b[0] != t {
		d.fail("tag %q, want %q", d.b[0], t)

		return false
	}

	d.b = d.b[1:]

	return true
}

func (d *decoder) take(n int) []byte {
	if d.err != nil {
		return nil
	}

	if len(d.b) < n {
		d.fail("truncated")

		return nil
	}

	v := d.b[:n]
	d.b = d.b[n:]

	return v
}

func (d *decoder) raw32() uint32 {
	if b := d.take(4); b != nil {
		return binary.BigEndian.Uint32(b)
	}

	return 0
}

func (d *decoder) raw64() uint64 {
	if b := d.take(8); b != nil {
		return binary.BigEndian.Uint64(b)
	}

	return 0
}

func (d *decoder) u32() uint32 {
	if !d.tag(tagU32) {
		return 0
	}

	return d.raw32()
}

func (d *decoder) u8() uint8 {
	if !d.tag(tagU8) {
		return 0
	}

	if b := d.take(1); b != nil {
		return b[0]
	}

	return 0
}

func (d *decoder) u64() uint64 {
	if !d.tag(tagU64) {
		return 0
	}

	return d.raw64()
}

func (d *decoder) s64() int64 {
	if !d.tag(tagS64) {
		return 0
	}

	return int64(d.raw64())
}

func (d *decoder) usec() uint64 {
	if !d.tag(tagUsec) {
		return 0
	}

	return d.raw64()
}

func (d *decoder) volume() Volume {
	if !d.tag(tagVolume) {
		return 0
	}

	return Volume(d.raw32())
}

func (d *decoder) boolean() bool {
	if d.err != nil {
		return false
	}

	if len(d.b) == 0 {
		d.fail("missing boolean")

		return false
	}

	switch d.b[0] {
	case tagTrue:
		d.b = d.b[1:]

		return true
	case tagFalse:
		d.b = d.b[1:]

		return false
	}

	d.fail("tag %q, want boolean", d.b[0])

	return false
}

func (d *decoder) rawString() string {
	i := slices.Index(d.b, 0)
	if i < 0 {
		d.fail("unterminated string")

		return ""
	}

	s := string(d.b[:i])
	d.b = d.b[i+1:]

	return s
}

func (d *decoder) str() string {
	if !d.tag(tagString) {
		return ""
	}

	return d.rawString()
}

func (d *decoder) strNull() (string, bool) {
	if d.err == nil && len(d.b) > 0 && d.b[0] == tagNull {
		d.b = d.b[1:]

		return "", false
	}

	return d.str(), true
}

func (d *decoder) optStr() string {
	s, _ := d.strNull()

	return s
}

func (d *decoder) arbitrary(n int) []byte {
	if !d.tag(tagArbitrary) {
		return nil
	}

	if l := d.raw32(); d.err == nil && int(l) != n {
		d.fail("arbitrary of %d bytes, want %d", l, n)

		return nil
	}

	return d.take(n)
}

func (d *decoder) sampleSpec() SampleSpec {
	if !d.tag(tagSpec) {
		return SampleSpec{}
	}

	b := d.take(6)
	if b == nil {
		return SampleSpec{}
	}

	return SampleSpec{Format: SampleFormat(b[0]), Channels: int(b[1]), Rate: int(binary.BigEndian.Uint32(b[2:]))}
}

func (d *decoder) count() int {
	b := d.take(1)
	if b == nil {
		return 0
	}

	if int(b[0]) > ChannelsMax {
		d.fail("%d channels", b[0])

		return 0
	}

	return int(b[0])
}

func (d *decoder) channelMap() ChannelMap {
	if !d.tag(tagMap) {
		return nil
	}

	n := d.count()

	b := d.take(n)
	if b == nil {
		return nil
	}

	m := make(ChannelMap, n)
	for i, p := range b {
		m[i] = ChannelPosition(p)
	}

	return m
}

func (d *decoder) cvolume() CVolume {
	if !d.tag(tagCVolume) {
		return nil
	}

	n := d.count()

	b := d.take(4 * n)
	if b == nil {
		return nil
	}

	v := make(CVolume, n)
	for i := range v {
		v[i] = Volume(binary.BigEndian.Uint32(b[4*i:]))
	}

	return v
}

func (d *decoder) proplist() Proplist {
	if !d.tag(tagProplist) {
		return nil
	}

	p := Proplist{}

	for d.err == nil {
		k, ok := d.strNull()
		if !ok || d.err != nil {
			break
		}

		n := d.u32()
		if d.err != nil {
			break
		}

		if n > propValueMax || k == "" {
			d.fail("property %q of %d bytes", k, n)

			break
		}

		v := d.arbitrary(int(n))
		if len(v) > 0 && v[len(v)-1] == 0 {
			v = v[:len(v)-1]
		}

		p[k] = string(v)
	}

	return p
}

func (d *decoder) timeval() time.Time {
	if !d.tag(tagTimeval) {
		return time.Time{}
	}

	sec, usec := d.raw32(), d.raw32()

	return time.Unix(int64(sec), int64(usec)*1000)
}

func (d *decoder) formatInfo() FormatInfo {
	if !d.tag(tagFormat) {
		return FormatInfo{}
	}

	return FormatInfo{Encoding: Encoding(d.u8()), Properties: d.proplist()}
}

func (d *decoder) finish() error {
	if d.err == nil && len(d.b) != 0 {
		d.fail("%d trailing bytes", len(d.b))
	}

	return d.err
}
