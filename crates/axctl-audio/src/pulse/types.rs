//! Sample formats, channel positions and volumes, mirroring Go
//! `pulse/types.go`.

pub type SampleFormat = u8;

pub const FORMAT_U8: SampleFormat = 0;
pub const FORMAT_ALAW: SampleFormat = 1;
pub const FORMAT_ULAW: SampleFormat = 2;
pub const FORMAT_S16LE: SampleFormat = 3;
pub const FORMAT_S16BE: SampleFormat = 4;
pub const FORMAT_F32LE: SampleFormat = 5;
pub const FORMAT_F32BE: SampleFormat = 6;
pub const FORMAT_S32LE: SampleFormat = 7;
pub const FORMAT_S32BE: SampleFormat = 8;
pub const FORMAT_S24LE: SampleFormat = 9;
pub const FORMAT_S24BE: SampleFormat = 10;
pub const FORMAT_S24IN32LE: SampleFormat = 11;
pub const FORMAT_S24IN32BE: SampleFormat = 12;
pub const FORMAT_INVALID: SampleFormat = 0xFF;

const FORMAT_NAMES: [&str; 13] = [
    "u8",
    "aLaw",
    "uLaw",
    "s16le",
    "s16be",
    "float32le",
    "float32be",
    "s32le",
    "s32be",
    "s24le",
    "s24be",
    "s24-32le",
    "s24-32be",
];
const FORMAT_SIZES: [usize; 13] = [1, 1, 1, 2, 2, 4, 4, 4, 4, 3, 3, 4, 4];

pub fn format_name(f: SampleFormat) -> &'static str {
    if (f as usize) < FORMAT_NAMES.len() {
        FORMAT_NAMES[f as usize]
    } else {
        "invalid"
    }
}

pub fn format_size(f: SampleFormat) -> usize {
    if (f as usize) < FORMAT_SIZES.len() {
        FORMAT_SIZES[f as usize]
    } else {
        0
    }
}

pub const CHANNELS_MAX: usize = 32;
pub const RATE_MAX: i32 = 768_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampleSpec {
    pub format: SampleFormat,
    pub channels: i32,
    pub rate: i32,
}

impl Default for SampleSpec {
    fn default() -> Self {
        Self {
            format: FORMAT_INVALID,
            channels: 0,
            rate: 0,
        }
    }
}

impl SampleSpec {
    pub fn valid(&self) -> bool {
        format_size(self.format) > 0
            && self.channels >= 1
            && self.channels <= CHANNELS_MAX as i32
            && self.rate >= 1
            && self.rate <= RATE_MAX
    }
    pub fn frame_size(&self) -> usize {
        format_size(self.format) * (self.channels.max(0) as usize)
    }
}

pub type ChannelPosition = u8;

pub const CH_MONO: ChannelPosition = 0;
pub const CH_FRONT_LEFT: ChannelPosition = 1;
pub const CH_FRONT_RIGHT: ChannelPosition = 2;
pub const CH_FRONT_CENTER: ChannelPosition = 3;
pub const CH_REAR_CENTER: ChannelPosition = 4;
pub const CH_REAR_LEFT: ChannelPosition = 5;
pub const CH_REAR_RIGHT: ChannelPosition = 6;
pub const CH_LFE: ChannelPosition = 7;
pub const CH_FRONT_LEFT_OF_CENTER: ChannelPosition = 8;
pub const CH_FRONT_RIGHT_OF_CENTER: ChannelPosition = 9;
pub const CH_SIDE_LEFT: ChannelPosition = 10;
pub const CH_SIDE_RIGHT: ChannelPosition = 11;
pub const CH_AUX0: ChannelPosition = 12;
pub const CH_TOP_CENTER: ChannelPosition = 44;

pub fn position_name(p: ChannelPosition) -> String {
    match p {
        CH_MONO => "mono".to_string(),
        CH_FRONT_LEFT => "front-left".to_string(),
        CH_FRONT_RIGHT => "front-right".to_string(),
        CH_FRONT_CENTER => "front-center".to_string(),
        CH_REAR_CENTER => "rear-center".to_string(),
        CH_REAR_LEFT => "rear-left".to_string(),
        CH_REAR_RIGHT => "rear-right".to_string(),
        CH_LFE => "lfe".to_string(),
        CH_FRONT_LEFT_OF_CENTER => "front-left-of-center".to_string(),
        CH_FRONT_RIGHT_OF_CENTER => "front-right-of-center".to_string(),
        CH_SIDE_LEFT => "side-left".to_string(),
        CH_SIDE_RIGHT => "side-right".to_string(),
        44 => "top-center".to_string(),
        45 => "top-front-left".to_string(),
        46 => "top-front-right".to_string(),
        47 => "top-front-center".to_string(),
        48 => "top-rear-left".to_string(),
        49 => "top-rear-right".to_string(),
        50 => "top-rear-center".to_string(),
        _ => {
            if p >= CH_AUX0 && p < CH_AUX0 + 32 {
                format!("aux{}", p - CH_AUX0)
            } else {
                "invalid".to_string()
            }
        }
    }
}

pub type ChannelMap = Vec<ChannelPosition>;

pub fn default_channel_map(channels: usize) -> Option<ChannelMap> {
    if channels < 1 || channels > CHANNELS_MAX {
        return None;
    }
    let base: &[ChannelPosition] = match channels.min(6) {
        1 => &[CH_MONO],
        2 => &[CH_FRONT_LEFT, CH_FRONT_RIGHT],
        3 => &[CH_FRONT_LEFT, CH_FRONT_RIGHT, CH_FRONT_CENTER],
        4 => &[
            CH_FRONT_LEFT,
            CH_FRONT_CENTER,
            CH_FRONT_RIGHT,
            CH_REAR_CENTER,
        ],
        5 => &[
            CH_FRONT_LEFT,
            CH_FRONT_RIGHT,
            CH_FRONT_CENTER,
            CH_REAR_LEFT,
            CH_REAR_RIGHT,
        ],
        _ => &[
            CH_FRONT_LEFT,
            CH_FRONT_LEFT_OF_CENTER,
            CH_FRONT_CENTER,
            CH_FRONT_RIGHT,
            CH_FRONT_RIGHT_OF_CENTER,
            CH_REAR_CENTER,
        ],
    };
    let mut m: ChannelMap = base.to_vec();
    // Go: start from the map for min(channels,5+1)... its defaultMaps
    // index is min(channels, len-1) with len 7 slots (0..6), so for
    // channels>=6 the 6-entry map is the base; AUX fills the rest.
    let mut i = 0u8;
    while m.len() < channels {
        m.push(CH_AUX0 + i);
        i += 1;
    }
    Some(m)
}

pub const VOLUME_MUTED: u32 = 0;
pub const VOLUME_NORM: u32 = 0x10000;
pub const VOLUME_MAX: u32 = 0x7FFF_FFFF;

pub fn volume_linear(v: u32) -> f64 {
    let f = v as f64 / VOLUME_NORM as f64;
    f * f * f
}

pub fn volume_db(v: u32) -> f64 {
    20.0 * volume_linear(v).log10()
}

pub fn clamp_volume(v: f64) -> u32 {
    let v = v.round();
    if v >= VOLUME_MAX as f64 {
        VOLUME_MAX
    } else if v <= 0.0 {
        0
    } else {
        v as u32
    }
}

pub fn volume_from_linear(f: f64) -> u32 {
    if f <= 0.0 {
        VOLUME_MUTED
    } else {
        clamp_volume(f.cbrt() * VOLUME_NORM as f64)
    }
}

pub fn volume_from_db(db: f64) -> u32 {
    volume_from_linear(10f64.powf(db / 20.0))
}

pub type CVolume = Vec<u32>;

pub fn cvolume_avg(c: &[u32]) -> u32 {
    if c.is_empty() {
        return VOLUME_MUTED;
    }
    let sum: u64 = c.iter().map(|v| *v as u64).sum();
    (sum / c.len() as u64) as u32
}

pub type Proplist = std::collections::HashMap<String, String>;

pub type Encoding = u8;
pub const ENCODING_ANY: Encoding = 0;
pub const ENCODING_PCM: Encoding = 1;

#[derive(Debug, Clone, Default)]
pub struct FormatInfo {
    pub encoding: Encoding,
    pub properties: Proplist,
}
