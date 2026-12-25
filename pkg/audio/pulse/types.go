// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import (
	"math"
	"strconv"
)

// SampleFormat is a PCM sample format.
type SampleFormat uint8

// Sample formats.
const (
	FormatU8 SampleFormat = iota
	FormatALaw
	FormatULaw
	FormatS16LE
	FormatS16BE
	FormatF32LE
	FormatF32BE
	FormatS32LE
	FormatS32BE
	FormatS24LE
	FormatS24BE
	FormatS24In32LE
	FormatS24In32BE
	FormatInvalid SampleFormat = 0xFF
)

var formatNames = [...]string{"u8", "aLaw", "uLaw", "s16le", "s16be", "float32le", "float32be", "s32le", "s32be",
	"s24le", "s24be", "s24-32le", "s24-32be"}

var formatSizes = [...]int{1, 1, 1, 2, 2, 4, 4, 4, 4, 3, 3, 4, 4}

// String returns the PulseAudio name of the format.
func (f SampleFormat) String() string {
	if int(f) < len(formatNames) {
		return formatNames[f]
	}

	return "invalid"
}

// Size is the size of one sample in bytes, 0 for an invalid format.
func (f SampleFormat) Size() int {
	if int(f) < len(formatSizes) {
		return formatSizes[f]
	}

	return 0
}

// Limits of a sample spec.
const (
	ChannelsMax = 32
	RateMax     = 768000
)

// SampleSpec describes a PCM stream.
type SampleSpec struct {
	Format   SampleFormat
	Channels int
	Rate     int
}

// Valid reports whether the spec is within PulseAudio's limits.
func (s SampleSpec) Valid() bool {
	return s.Format.Size() > 0 && s.Channels >= 1 && s.Channels <= ChannelsMax && s.Rate >= 1 && s.Rate <= RateMax
}

// FrameSize is the size of one frame in bytes.
func (s SampleSpec) FrameSize() int {
	return s.Format.Size() * s.Channels
}

// ChannelPosition is the speaker position of a channel.
type ChannelPosition uint8

// Channel positions.
const (
	ChannelMono ChannelPosition = iota
	ChannelFrontLeft
	ChannelFrontRight
	ChannelFrontCenter
	ChannelRearCenter
	ChannelRearLeft
	ChannelRearRight
	ChannelLFE
	ChannelFrontLeftOfCenter
	ChannelFrontRightOfCenter
	ChannelSideLeft
	ChannelSideRight
	ChannelAux0
)

// Top channel positions.
const (
	ChannelTopCenter ChannelPosition = 44 + iota
	ChannelTopFrontLeft
	ChannelTopFrontRight
	ChannelTopFrontCenter
	ChannelTopRearLeft
	ChannelTopRearRight
	ChannelTopRearCenter
)

var positionNames = map[ChannelPosition]string{
	ChannelMono: "mono", ChannelFrontLeft: "front-left", ChannelFrontRight: "front-right",
	ChannelFrontCenter: "front-center", ChannelRearCenter: "rear-center", ChannelRearLeft: "rear-left",
	ChannelRearRight: "rear-right", ChannelLFE: "lfe", ChannelFrontLeftOfCenter: "front-left-of-center",
	ChannelFrontRightOfCenter: "front-right-of-center", ChannelSideLeft: "side-left", ChannelSideRight: "side-right",
	ChannelTopCenter: "top-center", ChannelTopFrontLeft: "top-front-left", ChannelTopFrontRight: "top-front-right",
	ChannelTopFrontCenter: "top-front-center", ChannelTopRearLeft: "top-rear-left", ChannelTopRearRight: "top-rear-right",
	ChannelTopRearCenter: "top-rear-center",
}

// String returns the PulseAudio name of the position.
func (p ChannelPosition) String() string {
	if n, ok := positionNames[p]; ok {
		return n
	}

	if p >= ChannelAux0 && p < ChannelAux0+32 {
		return "aux" + strconv.Itoa(int(p-ChannelAux0))
	}

	return "invalid"
}

// ChannelMap is the position of each channel.
type ChannelMap []ChannelPosition

var defaultMaps = [...]ChannelMap{
	1: {ChannelMono},
	2: {ChannelFrontLeft, ChannelFrontRight},
	3: {ChannelFrontLeft, ChannelFrontRight, ChannelFrontCenter},
	4: {ChannelFrontLeft, ChannelFrontCenter, ChannelFrontRight, ChannelRearCenter},
	5: {ChannelFrontLeft, ChannelFrontRight, ChannelFrontCenter, ChannelRearLeft, ChannelRearRight},
	6: {ChannelFrontLeft, ChannelFrontLeftOfCenter, ChannelFrontCenter, ChannelFrontRight, ChannelFrontRightOfCenter, ChannelRearCenter},
}

// DefaultChannelMap returns libpulse's default map (AIFF order, AUX beyond 6), nil if out of range.
func DefaultChannelMap(channels int) ChannelMap {
	if channels < 1 || channels > ChannelsMax {
		return nil
	}

	m := append(ChannelMap(nil), defaultMaps[min(channels, len(defaultMaps)-1)]...)
	for i := 0; len(m) < channels; i++ {
		m = append(m, ChannelAux0+ChannelPosition(i))
	}

	return m
}

// Volume is a software volume, 0 is muted and VolumeNorm is 100%.
type Volume uint32

// Volume limits.
const (
	VolumeMuted Volume = 0
	VolumeNorm  Volume = 0x10000
	VolumeMax   Volume = 0x7FFFFFFF
)

// Linear is the volume as a linear amplitude factor.
func (v Volume) Linear() float64 {
	f := float64(v) / float64(VolumeNorm)

	return f * f * f
}

// DB is the volume in decibels, -Inf when muted.
func (v Volume) DB() float64 {
	return 20 * math.Log10(v.Linear())
}

// VolumeFromLinear converts a linear amplitude factor to a volume.
func VolumeFromLinear(f float64) Volume {
	if f <= 0 {
		return VolumeMuted
	}

	return clampVolume(math.Cbrt(f) * float64(VolumeNorm))
}

// VolumeFromDB converts decibels to a volume.
func VolumeFromDB(db float64) Volume {
	return VolumeFromLinear(math.Pow(10, db/20))
}

func clampVolume(v float64) Volume {
	v = math.Round(v)
	if v >= float64(VolumeMax) {
		return VolumeMax
	}

	return Volume(v)
}

// CVolume is a volume per channel.
type CVolume []Volume

// Avg is the average of the channel volumes.
func (c CVolume) Avg() Volume {
	if len(c) == 0 {
		return VolumeMuted
	}

	var sum uint64
	for _, v := range c {
		sum += uint64(v)
	}

	return Volume(sum / uint64(len(c)))
}

// Proplist is a set of properties; values are strings.
type Proplist map[string]string

// Encoding is the encoding of a stream format.
type Encoding uint8

// Stream encodings.
const (
	EncodingAny Encoding = iota
	EncodingPCM
	EncodingAC3
	EncodingEAC3
	EncodingMPEG
	EncodingDTS
	EncodingMPEG2AAC
	EncodingTrueHD
	EncodingDTSHD
	EncodingInvalid Encoding = 0xFF
)

// FormatInfo is a stream format with its properties.
type FormatInfo struct {
	Encoding   Encoding
	Properties Proplist
}
