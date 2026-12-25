// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import (
	"bytes"
	"errors"
	"reflect"
	"strings"
	"testing"
	"time"
)

func TestEncodeGolden(t *testing.T) {
	for _, c := range []struct {
		name string
		enc  func(*encoder)
		want []byte
	}{
		{"u32", func(e *encoder) { e.u32(0x01020304) }, []byte{'L', 1, 2, 3, 4}},
		{"u8", func(e *encoder) { e.u8(7) }, []byte{'B', 7}},
		{"u64", func(e *encoder) { e.u64(0x0102030405060708) }, []byte{'R', 1, 2, 3, 4, 5, 6, 7, 8}},
		{"s64", func(e *encoder) { e.s64(-2) }, []byte{'r', 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE}},
		{"usec", func(e *encoder) { e.usec(1) }, []byte{'U', 0, 0, 0, 0, 0, 0, 0, 1}},
		{"volume", func(e *encoder) { e.volume(VolumeNorm) }, []byte{'V', 0, 1, 0, 0}},
		{"bool", func(e *encoder) { e.boolean(true); e.boolean(false) }, []byte{'1', '0'}},
		{"string", func(e *encoder) { e.str("ab") }, []byte{'t', 'a', 'b', 0}},
		{"empty string", func(e *encoder) { e.str("") }, []byte{'t', 0}},
		{"null", func(e *encoder) { e.null() }, []byte{'N'}},
		{"optional", func(e *encoder) { e.optStr(""); e.optStr("x") }, []byte{'N', 't', 'x', 0}},
		{"arbitrary", func(e *encoder) { e.arbitrary([]byte{9, 8}) }, []byte{'x', 0, 0, 0, 2, 9, 8}},
		{"sample spec", func(e *encoder) { e.sampleSpec(SampleSpec{FormatS16LE, 2, 44100}) }, []byte{'a', 3, 2, 0, 0, 0xAC, 0x44}},
		{"channel map", func(e *encoder) { e.channelMap(ChannelMap{ChannelFrontLeft, ChannelFrontRight}) }, []byte{'m', 2, 1, 2}},
		{"cvolume", func(e *encoder) { e.cvolume(CVolume{VolumeNorm, 0x8000}) }, []byte{'v', 2, 0, 1, 0, 0, 0, 0, 0x80, 0}},
		{"proplist", func(e *encoder) { e.proplist(Proplist{"a": "b"}) },
			[]byte{'P', 't', 'a', 0, 'L', 0, 0, 0, 2, 'x', 0, 0, 0, 2, 'b', 0, 'N'}},
		{"timeval", func(e *encoder) { e.timeval(time.Unix(1, 500000000)) }, []byte{'T', 0, 0, 0, 1, 0, 7, 0xA1, 0x20}},
		{"format info", func(e *encoder) { e.formatInfo(FormatInfo{Encoding: EncodingPCM}) }, []byte{'f', 'B', 1, 'P', 'N'}},
	} {
		var e encoder
		c.enc(&e)

		if e.err != nil || !bytes.Equal(e.b, c.want) {
			t.Errorf("%s: % x (%v), want % x", c.name, e.b, e.err, c.want)
		}
	}
}

func TestEncodeErrors(t *testing.T) {
	for name, enc := range map[string]func(*encoder){
		"nul in string":  func(e *encoder) { e.str("a\x00b") },
		"33 channels":    func(e *encoder) { e.channelMap(make(ChannelMap, 33)) },
		"33 volumes":     func(e *encoder) { e.cvolume(make(CVolume, 33)) },
		"empty key":      func(e *encoder) { e.proplist(Proplist{"": "x"}) },
		"huge property":  func(e *encoder) { e.proplist(Proplist{"k": strings.Repeat("x", propValueMax)}) },
		"channels range": func(e *encoder) { e.sampleSpec(SampleSpec{FormatS16LE, 300, 48000}) },
	} {
		var e encoder
		enc(&e)

		if e.err == nil {
			t.Errorf("%s: no error", name)
		}
	}
}

func TestRoundTrip(t *testing.T) {
	spec := SampleSpec{FormatF32LE, 6, 96000}
	cmap := ChannelMap{ChannelFrontLeft, ChannelFrontRight, ChannelFrontCenter, ChannelLFE, ChannelRearLeft, ChannelRearRight}
	vol := CVolume{0, VolumeNorm, VolumeMax, 1, 2, 3}
	props := Proplist{"application.name": "test", "media.role": "music", "empty": ""}
	tv := time.Unix(1700000000, 123456000)
	fi := FormatInfo{Encoding: EncodingAC3, Properties: Proplist{"format.rate": "48000"}}

	var e encoder
	e.u32(42)
	e.u8(9)
	e.u64(1 << 40)
	e.s64(-1 << 40)
	e.usec(12345)
	e.volume(VolumeNorm / 2)
	e.boolean(true)
	e.str("")
	e.null()
	e.str("hello")
	e.arbitrary([]byte("raw"))
	e.sampleSpec(spec)
	e.channelMap(cmap)
	e.cvolume(vol)
	e.proplist(props)
	e.timeval(tv)
	e.formatInfo(fi)

	if e.err != nil {
		t.Fatal(e.err)
	}

	d := decoder{b: e.b}

	got := []any{d.u32(), d.u8(), d.u64(), d.s64(), d.usec(), d.volume(), d.boolean()}
	want := []any{uint32(42), uint8(9), uint64(1 << 40), int64(-1 << 40), uint64(12345), VolumeNorm / 2, true}

	if !reflect.DeepEqual(got, want) {
		t.Errorf("scalars %v, want %v", got, want)
	}

	if s, ok := d.strNull(); s != "" || !ok {
		t.Errorf("empty string decoded as %q, %v", s, ok)
	}

	if s, ok := d.strNull(); s != "" || ok {
		t.Errorf("NULL decoded as %q, %v", s, ok)
	}

	if s := d.str(); s != "hello" {
		t.Errorf("string %q", s)
	}

	if b := d.arbitrary(3); string(b) != "raw" {
		t.Errorf("arbitrary %q", b)
	}

	if s := d.sampleSpec(); s != spec {
		t.Errorf("spec %+v", s)
	}

	if m := d.channelMap(); !reflect.DeepEqual(m, cmap) {
		t.Errorf("map %v", m)
	}

	if v := d.cvolume(); !reflect.DeepEqual(v, vol) {
		t.Errorf("volume %v", v)
	}

	if p := d.proplist(); !reflect.DeepEqual(p, props) {
		t.Errorf("proplist %v", p)
	}

	if tt := d.timeval(); !tt.Equal(tv) {
		t.Errorf("timeval %v, want %v", tt, tv)
	}

	if f := d.formatInfo(); !reflect.DeepEqual(f, fi) {
		t.Errorf("format %+v", f)
	}

	if err := d.finish(); err != nil {
		t.Fatal(err)
	}
}

func TestDecodeErrors(t *testing.T) {
	for _, c := range []struct {
		name string
		b    []byte
		dec  func(*decoder)
	}{
		{"wrong tag", []byte{'B', 1}, func(d *decoder) { d.u32() }},
		{"empty", nil, func(d *decoder) { d.u32() }},
		{"truncated u32", []byte{'L', 1, 2}, func(d *decoder) { d.u32() }},
		{"trailing", []byte{'L', 0, 0, 0, 1, '1'}, func(d *decoder) { d.u32() }},
		{"not a bool", []byte{'x'}, func(d *decoder) { d.boolean() }},
		{"unterminated", []byte{'t', 'a', 'b'}, func(d *decoder) { d.str() }},
		{"null as string", []byte{'N'}, func(d *decoder) { d.str() }},
		{"33 channels", append([]byte{'m', 33}, make([]byte, 33)...), func(d *decoder) { d.channelMap() }},
		{"short cvolume", []byte{'v', 2, 0, 0, 0, 1}, func(d *decoder) { d.cvolume() }},
		{"arbitrary length", []byte{'x', 0, 0, 0, 3, 1, 2, 3}, func(d *decoder) { d.arbitrary(2) }},
		{"huge property", []byte{'P', 't', 'k', 0, 'L', 0, 1, 0, 1}, func(d *decoder) { d.proplist() }},
		{"unterminated proplist", []byte{'P', 't', 'k', 0, 'L', 0, 0, 0, 1, 'x', 0, 0, 0, 1, 0}, func(d *decoder) { d.proplist() }},
		{"property length mismatch", []byte{'P', 't', 'k', 0, 'L', 0, 0, 0, 2, 'x', 0, 0, 0, 1, 0, 'N'}, func(d *decoder) { d.proplist() }},
	} {
		d := decoder{b: c.b}
		c.dec(&d)

		if err := d.finish(); !errors.Is(err, ErrProtocol) {
			t.Errorf("%s: %v, want ErrProtocol", c.name, err)
		}
	}
}

func TestFrames(t *testing.T) {
	b := appendFrameHeader(nil, 3, 7, -5, 2)
	b = append(b, 1, 2, 3)

	var hdr [frameHeader]byte

	f, _, err := readFrame(bytes.NewReader(b), &hdr, nil)
	if err != nil {
		t.Fatal(err)
	}

	if f.channel != 7 || f.offset != -5 || f.seek != 2 || !bytes.Equal(f.payload, []byte{1, 2, 3}) {
		t.Fatalf("frame %+v", f)
	}

	cf, err := controlFrame(20, 5, func(e *encoder) { e.str("x") })
	if err != nil {
		t.Fatal(err)
	}

	f, _, err = readFrame(bytes.NewReader(cf), &hdr, nil)
	if err != nil || f.channel != controlChannel || len(f.payload) != 13 {
		t.Fatalf("control frame %+v, %v", f, err)
	}

	for name, bad := range map[string][]byte{
		"zero length":   appendFrameHeader(nil, 0, controlChannel, 0, 0),
		"too long":      appendFrameHeader(nil, frameMax+1, 1, 0, 0),
		"shm flag":      append(appendFrameHeader(nil, 1, 1, 0, 0x80000000), 0),
		"seek mode 4":   append(appendFrameHeader(nil, 1, 1, 0, 4), 0),
		"control flags": append(appendFrameHeader(nil, 1, controlChannel, 0, 1), 0),
	} {
		if _, _, err := readFrame(bytes.NewReader(bad), &hdr, nil); !errors.Is(err, ErrProtocol) {
			t.Errorf("%s: %v, want ErrProtocol", name, err)
		}
	}

	if _, _, err := readFrame(bytes.NewReader(b[:22]), &hdr, nil); err == nil {
		t.Error("truncated payload accepted")
	}
}

func decodeAny(b []byte) error {
	d := decoder{b: b}

	for d.err == nil && len(d.b) > 0 {
		switch d.b[0] {
		case tagString:
			d.str()
		case tagNull:
			d.strNull()
		case tagU32:
			d.u32()
		case tagU8:
			d.u8()
		case tagU64:
			d.u64()
		case tagS64:
			d.s64()
		case tagSpec:
			d.sampleSpec()
		case tagArbitrary:
			if len(d.b) >= 5 {
				d.arbitrary(int(uint32(d.b[1])<<24 | uint32(d.b[2])<<16 | uint32(d.b[3])<<8 | uint32(d.b[4])))
			} else {
				d.arbitrary(0)
			}
		case tagTrue, tagFalse:
			d.boolean()
		case tagTimeval:
			d.timeval()
		case tagUsec:
			d.usec()
		case tagMap:
			d.channelMap()
		case tagCVolume:
			d.cvolume()
		case tagProplist:
			d.proplist()
		case tagVolume:
			d.volume()
		case tagFormat:
			d.formatInfo()
		default:
			d.u32()
		}
	}

	return d.finish()
}

func FuzzDecode(f *testing.F) {
	var e encoder
	e.u32(1)
	e.str("x")
	e.proplist(Proplist{"a": "b"})
	e.formatInfo(FormatInfo{Encoding: EncodingPCM, Properties: Proplist{"k": "v"}})
	e.cvolume(CVolume{1, 2})
	e.channelMap(ChannelMap{1, 2})
	e.sampleSpec(SampleSpec{FormatS16LE, 2, 48000})
	e.timeval(time.Unix(5, 0))
	f.Add(e.b)

	f.Fuzz(func(t *testing.T, b []byte) {
		_ = decodeAny(b)
	})
}

func FuzzFrame(f *testing.F) {
	cf, _ := controlFrame(2, 1, func(e *encoder) { e.u32(3) })
	f.Add(cf)
	f.Add(append(appendFrameHeader(nil, 4, 0, 0, 0), 1, 2, 3, 4))

	f.Fuzz(func(t *testing.T, b []byte) {
		var hdr [frameHeader]byte

		r := bytes.NewReader(b)
		for {
			fr, _, err := readFrame(r, &hdr, nil)
			if err != nil {
				return
			}

			if len(fr.payload) == 0 || len(fr.payload) > frameMax {
				t.Fatalf("payload of %d bytes", len(fr.payload))
			}
		}
	})
}
