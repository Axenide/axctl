//! Tag-structured encoding/decoding, mirroring Go `pulse/tagstruct.go`.

use super::errors::PulseError;
use super::types::*;

pub const TAG_STRING: u8 = b't';
pub const TAG_NULL: u8 = b'N';
pub const TAG_U32: u8 = b'L';
pub const TAG_U8: u8 = b'B';
pub const TAG_U64: u8 = b'R';
pub const TAG_S64: u8 = b'r';
pub const TAG_SPEC: u8 = b'a';
pub const TAG_ARBITRARY: u8 = b'x';
pub const TAG_TRUE: u8 = b'1';
pub const TAG_FALSE: u8 = b'0';
pub const TAG_TIMEVAL: u8 = b'T';
pub const TAG_USEC: u8 = b'U';
pub const TAG_MAP: u8 = b'm';
pub const TAG_CVOLUME: u8 = b'v';
pub const TAG_PROPLIST: u8 = b'P';
pub const TAG_VOLUME: u8 = b'V';
pub const TAG_FORMAT: u8 = b'f';

pub const PROP_VALUE_MAX: usize = 64 << 10;

#[derive(Default)]
pub struct Encoder {
    pub b: Vec<u8>,
    pub err: Option<String>,
}

impl Encoder {
    pub fn new() -> Self {
        Self::default()
    }

    fn fail(&mut self, msg: String) {
        if self.err.is_none() {
            self.err = Some(format!("pulse: {msg}"));
        }
    }

    pub fn u32(&mut self, v: u32) {
        self.b.push(TAG_U32);
        self.b.extend_from_slice(&v.to_be_bytes());
    }

    pub fn u8(&mut self, v: u8) {
        self.b.push(TAG_U8);
        self.b.push(v);
    }

    pub fn u64(&mut self, v: u64) {
        self.b.push(TAG_U64);
        self.b.extend_from_slice(&v.to_be_bytes());
    }

    pub fn s64(&mut self, v: i64) {
        self.b.push(TAG_S64);
        self.b.extend_from_slice(&v.to_be_bytes());
    }

    pub fn usec(&mut self, v: u64) {
        self.b.push(TAG_USEC);
        self.b.extend_from_slice(&v.to_be_bytes());
    }

    pub fn volume(&mut self, v: u32) {
        self.b.push(TAG_VOLUME);
        self.b.extend_from_slice(&v.to_be_bytes());
    }

    pub fn boolean(&mut self, v: bool) {
        self.b.push(if v { TAG_TRUE } else { TAG_FALSE });
    }

    pub fn str(&mut self, s: &str) {
        if s.as_bytes().contains(&0) {
            self.fail(format!("string {s:?} contains NUL"));
            return;
        }
        self.b.push(TAG_STRING);
        self.b.extend_from_slice(s.as_bytes());
        self.b.push(0);
    }

    pub fn null(&mut self) {
        self.b.push(TAG_NULL);
    }

    pub fn opt_str(&mut self, s: &str) {
        if s.is_empty() {
            self.null();
        } else {
            self.str(s);
        }
    }

    pub fn arbitrary(&mut self, b: &[u8]) {
        self.b.push(TAG_ARBITRARY);
        self.b.extend_from_slice(&(b.len() as u32).to_be_bytes());
        self.b.extend_from_slice(b);
    }

    pub fn sample_spec(&mut self, s: SampleSpec) {
        if s.channels < 0 || s.channels > 0xFF || s.rate < 0 {
            self.fail(format!(
                "invalid sample spec format={} channels={} rate={}",
                s.format, s.channels, s.rate
            ));
            return;
        }
        self.b.push(TAG_SPEC);
        self.b.push(s.format);
        self.b.push(s.channels as u8);
        self.b.extend_from_slice(&(s.rate as u32).to_be_bytes());
    }

    pub fn channel_map(&mut self, m: &[ChannelPosition]) {
        if m.len() > CHANNELS_MAX {
            self.fail(format!("channel map with {} channels", m.len()));
            return;
        }
        self.b.push(TAG_MAP);
        self.b.push(m.len() as u8);
        self.b.extend_from_slice(m);
    }

    pub fn cvolume(&mut self, v: &[u32]) {
        if v.len() > CHANNELS_MAX {
            self.fail(format!("volume with {} channels", v.len()));
            return;
        }
        self.b.push(TAG_CVOLUME);
        self.b.push(v.len() as u8);
        for x in v {
            self.b.extend_from_slice(&x.to_be_bytes());
        }
    }

    pub fn proplist(&mut self, p: &Proplist) {
        self.b.push(TAG_PROPLIST);
        let mut keys: Vec<&String> = p.keys().collect();
        keys.sort();
        for k in keys {
            let v = &p[k];
            if !valid_key(k) || v.len() + 1 > PROP_VALUE_MAX {
                self.fail(format!("invalid property {k:?}"));
                return;
            }
            self.str(k);
            self.u32((v.len() + 1) as u32);
            let mut with_nul = v.as_bytes().to_vec();
            with_nul.push(0);
            self.arbitrary(&with_nul);
        }
        self.null();
    }

    pub fn format_info(&mut self, f: &FormatInfo) {
        self.b.push(TAG_FORMAT);
        self.u8(f.encoding);
        self.proplist(&f.properties);
    }
}

fn valid_key(k: &str) -> bool {
    !k.is_empty() && k.bytes().all(|b| b != 0 && b < 0x80)
}

pub struct Decoder {
    pub b: Vec<u8>,
    pub pos: usize,
    pub err: Option<PulseError>,
}

impl Decoder {
    pub fn new(b: Vec<u8>) -> Self {
        Self {
            b,
            pos: 0,
            err: None,
        }
    }

    fn remaining(&self) -> usize {
        self.b.len() - self.pos
    }

    fn fail(&mut self, msg: String) {
        if self.err.is_none() {
            self.err = Some(PulseError::protocol(&msg));
        }
    }

    fn tag(&mut self, t: u8) -> bool {
        if self.err.is_some() {
            return false;
        }
        if self.remaining() == 0 {
            self.fail(format!("missing {}", quote_char(t)));
            return false;
        }
        if self.b[self.pos] != t {
            self.fail(format!(
                "tag {}, want {}",
                quote_char(self.b[self.pos]),
                quote_char(t)
            ));
            return false;
        }
        self.pos += 1;
        true
    }

    fn take(&mut self, n: usize) -> Option<Vec<u8>> {
        if self.err.is_some() {
            return None;
        }
        if self.remaining() < n {
            self.fail("truncated".to_string());
            return None;
        }
        let v = self.b[self.pos..self.pos + n].to_vec();
        self.pos += n;
        Some(v)
    }

    fn raw32(&mut self) -> u32 {
        match self.take(4) {
            Some(b) => u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
            None => 0,
        }
    }

    fn raw64(&mut self) -> u64 {
        match self.take(8) {
            Some(b) => u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
            None => 0,
        }
    }

    pub fn u32(&mut self) -> u32 {
        if !self.tag(TAG_U32) {
            return 0;
        }
        self.raw32()
    }

    pub fn u8(&mut self) -> u8 {
        if !self.tag(TAG_U8) {
            return 0;
        }
        self.take(1).map(|b| b[0]).unwrap_or(0)
    }

    pub fn u64(&mut self) -> u64 {
        if !self.tag(TAG_U64) {
            return 0;
        }
        self.raw64()
    }

    pub fn s64(&mut self) -> i64 {
        if !self.tag(TAG_S64) {
            return 0;
        }
        self.raw64() as i64
    }

    pub fn usec(&mut self) -> u64 {
        if !self.tag(TAG_USEC) {
            return 0;
        }
        self.raw64()
    }

    pub fn volume(&mut self) -> u32 {
        if !self.tag(TAG_VOLUME) {
            return 0;
        }
        self.raw32()
    }

    pub fn boolean(&mut self) -> bool {
        if self.err.is_some() {
            return false;
        }
        if self.remaining() == 0 {
            self.fail("missing boolean".to_string());
            return false;
        }
        match self.b[self.pos] {
            TAG_TRUE => {
                self.pos += 1;
                true
            }
            TAG_FALSE => {
                self.pos += 1;
                false
            }
            other => {
                self.fail(format!("tag {}, want boolean", quote_char(other)));
                false
            }
        }
    }

    fn raw_string(&mut self) -> String {
        match self.b[self.pos..].iter().position(|&c| c == 0) {
            Some(i) => {
                let s = String::from_utf8_lossy(&self.b[self.pos..self.pos + i]).into_owned();
                self.pos += i + 1;
                s
            }
            None => {
                self.fail("unterminated string".to_string());
                String::new()
            }
        }
    }

    pub fn str(&mut self) -> String {
        if !self.tag(TAG_STRING) {
            return String::new();
        }
        self.raw_string()
    }

    pub fn str_null(&mut self) -> (String, bool) {
        if self.err.is_none() && self.remaining() > 0 && self.b[self.pos] == TAG_NULL {
            self.pos += 1;
            return (String::new(), false);
        }
        (self.str(), true)
    }

    pub fn opt_str(&mut self) -> String {
        self.str_null().0
    }

    pub fn arbitrary(&mut self, n: usize) -> Vec<u8> {
        if !self.tag(TAG_ARBITRARY) {
            return Vec::new();
        }
        let l = self.raw32();
        if self.err.is_none() && l as usize != n {
            self.fail(format!("arbitrary of {l} bytes, want {n}"));
            return Vec::new();
        }
        self.take(n).unwrap_or_default()
    }

    pub fn sample_spec(&mut self) -> SampleSpec {
        if !self.tag(TAG_SPEC) {
            return SampleSpec::default();
        }
        match self.take(6) {
            Some(b) => SampleSpec {
                format: b[0],
                channels: b[1] as i32,
                rate: u32::from_be_bytes([b[2], b[3], b[4], b[5]]) as i32,
            },
            None => SampleSpec::default(),
        }
    }

    fn count(&mut self) -> usize {
        match self.take(1) {
            Some(b) => {
                if b[0] as usize > CHANNELS_MAX {
                    self.fail(format!("{} channels", b[0]));
                    return 0;
                }
                b[0] as usize
            }
            None => 0,
        }
    }

    pub fn channel_map(&mut self) -> ChannelMap {
        if !self.tag(TAG_MAP) {
            return Vec::new();
        }
        let n = self.count();
        self.take(n).unwrap_or_default()
    }

    pub fn cvolume(&mut self) -> CVolume {
        if !self.tag(TAG_CVOLUME) {
            return Vec::new();
        }
        let n = self.count();
        match self.take(4 * n) {
            Some(b) => (0..n)
                .map(|i| u32::from_be_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]))
                .collect(),
            None => Vec::new(),
        }
    }

    pub fn proplist(&mut self) -> Proplist {
        let mut p = Proplist::new();
        if !self.tag(TAG_PROPLIST) {
            return p;
        }
        while self.err.is_none() {
            let (k, ok) = self.str_null();
            if !ok || self.err.is_some() {
                break;
            }
            let n = self.u32();
            if self.err.is_some() {
                break;
            }
            if n as usize > PROP_VALUE_MAX || k.is_empty() {
                self.fail(format!("property {k:?} of {n} bytes"));
                break;
            }
            let mut v = self.arbitrary(n as usize);
            if !v.is_empty() && v[v.len() - 1] == 0 {
                v.pop();
            }
            p.insert(k, String::from_utf8_lossy(&v).into_owned());
        }
        p
    }

    pub fn format_info(&mut self) -> FormatInfo {
        if !self.tag(TAG_FORMAT) {
            return FormatInfo::default();
        }
        FormatInfo {
            encoding: self.u8(),
            properties: self.proplist(),
        }
    }

    pub fn finish(&mut self) -> Result<(), PulseError> {
        if self.err.is_none() && self.remaining() != 0 {
            let n = self.remaining();
            self.fail(format!("{n} trailing bytes"));
        }
        match self.err.take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pos >= self.b.len()
    }

    pub fn has_error(&self) -> bool {
        self.err.is_some()
    }
}

fn quote_char(c: u8) -> String {
    if c.is_ascii_graphic() || c == b' ' {
        format!("'{}'", c as char)
    } else {
        format!("'{c}'")
    }
}
