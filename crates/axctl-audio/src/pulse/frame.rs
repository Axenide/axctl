//! Frame header handling, mirroring Go `pulse/frame.go`.

use std::io::{self, Read};

use super::errors::PulseError;

pub const FRAME_HEADER: usize = 20;
pub const FRAME_MAX: usize = 16 << 20;
pub const CONTROL_CHANNEL: u32 = 0xFFFF_FFFF;
pub const NO_TAG: u32 = 0xFFFF_FFFF;

pub struct Frame {
    pub channel: u32,
    #[allow(dead_code)]
    pub offset: i64,
    #[allow(dead_code)]
    pub seek: u32,
    pub payload: Vec<u8>,
}

pub fn read_frame(reader: &mut impl Read) -> Result<Frame, PulseError> {
    let mut hdr = [0u8; FRAME_HEADER];
    reader.read_exact(&mut hdr).map_err(|e| io_to_pulse(e))?;
    let n = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
    let channel = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    let offset_hi = u32::from_be_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as u64;
    let offset_lo = u32::from_be_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as u64;
    let offset = ((offset_hi << 32) | offset_lo) as i64;
    let flags = u32::from_be_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]);

    if n == 0 || n > FRAME_MAX {
        return Err(PulseError::protocol(&format!("frame of {n} bytes")));
    }
    if flags & !0xFF != 0 || flags & 0xFF > 3 {
        return Err(PulseError::protocol(&format!("frame flags {flags:#x}")));
    }
    if channel == CONTROL_CHANNEL && flags != 0 {
        return Err(PulseError::protocol(&format!(
            "control frame flags {flags:#x}"
        )));
    }

    let mut payload = vec![0u8; n];
    reader.read_exact(&mut payload).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            PulseError::Message("unexpected EOF".to_string())
        } else {
            io_to_pulse(e)
        }
    })?;

    Ok(Frame {
        channel,
        offset,
        seek: flags,
        payload,
    })
}

pub fn io_to_pulse(e: io::Error) -> PulseError {
    PulseError::Disconnected(e.to_string())
}

pub fn append_frame_header(b: &mut Vec<u8>, n: usize, channel: u32, offset: i64, seek: u32) {
    b.extend_from_slice(&(n as u32).to_be_bytes());
    b.extend_from_slice(&channel.to_be_bytes());
    b.extend_from_slice(&(((offset as u64) >> 32) as u32).to_be_bytes());
    b.extend_from_slice(&(offset as u32).to_be_bytes());
    b.extend_from_slice(&seek.to_be_bytes());
}

pub fn control_frame(
    command: u32,
    tag: u32,
    body: &dyn Fn(&mut super::tagstruct::Encoder),
) -> Result<Vec<u8>, PulseError> {
    let mut e = super::tagstruct::Encoder::new();
    e.b = vec![0u8; FRAME_HEADER];
    e.u32(command);
    e.u32(tag);
    body(&mut e);
    if let Some(err) = e.err {
        return Err(PulseError::Message(err));
    }
    let n = e.b.len() - FRAME_HEADER;
    if n > FRAME_MAX {
        return Err(PulseError::Message(format!("pulse: request of {n} bytes")));
    }
    let mut out = Vec::with_capacity(FRAME_HEADER + n);
    append_frame_header(&mut out, n, CONTROL_CHANNEL, 0, 0);
    out.extend_from_slice(&e.b[FRAME_HEADER..]);
    Ok(out)
}
