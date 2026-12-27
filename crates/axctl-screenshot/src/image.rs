//! Pixel conversion and composition ported from Go
//! `pkg/screenshot/image.go`.

pub(crate) const MAX_FRAME_PIXELS: u64 = 64_000_000;
pub(crate) const MAX_FRAME_BYTES: u64 = MAX_FRAME_PIXELS * 4;

fn checked_rgba_len(width: i32, height: i32) -> Result<usize, String> {
    if width <= 0 || height <= 0 {
        return Err(format!("invalid image size {width}x{height}"));
    }
    let pixels = (width as u64)
        .checked_mul(height as u64)
        .ok_or_else(|| format!("image size overflow {width}x{height}"))?;
    if pixels > MAX_FRAME_PIXELS {
        return Err(format!(
            "image size {width}x{height} exceeds maximum of {MAX_FRAME_PIXELS} pixels"
        ));
    }
    let bytes = pixels
        .checked_mul(4)
        .ok_or_else(|| format!("image size overflow {width}x{height}"))?;
    usize::try_from(bytes).map_err(|_| format!("image size overflow {width}x{height}"))
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FrameGeometry {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub size: u64,
    pub size_i32: i32,
}

fn invalid_buffer_msg(width: u32, height: u32, stride: u64) -> String {
    format!("invalid screencopy buffer {width}x{height} stride {stride}")
}

pub(crate) fn checked_frame_geometry(
    width: u32,
    height: u32,
    stride: u64,
) -> Result<FrameGeometry, String> {
    if width == 0 || height == 0 {
        return Err(invalid_buffer_msg(width, height, stride));
    }
    let pixels = (width as u64)
        .checked_mul(height as u64)
        .ok_or_else(|| invalid_buffer_msg(width, height, stride))?;
    if pixels > MAX_FRAME_PIXELS {
        return Err(format!(
            "screencopy buffer {width}x{height} exceeds maximum of {MAX_FRAME_PIXELS} pixels"
        ));
    }
    let min_stride = (width as u64)
        .checked_mul(4)
        .ok_or_else(|| invalid_buffer_msg(width, height, stride))?;
    if stride < min_stride {
        return Err(invalid_buffer_msg(width, height, stride));
    }
    let size = stride
        .checked_mul(height as u64)
        .ok_or_else(|| invalid_buffer_msg(width, height, stride))?;
    if size > MAX_FRAME_BYTES {
        return Err(format!(
            "screencopy buffer {width}x{height} stride {stride} exceeds maximum of {MAX_FRAME_BYTES} bytes"
        ));
    }
    Ok(FrameGeometry {
        width: i32::try_from(width).map_err(|_| invalid_buffer_msg(width, height, stride))?,
        height: i32::try_from(height).map_err(|_| invalid_buffer_msg(width, height, stride))?,
        stride: i32::try_from(stride).map_err(|_| invalid_buffer_msg(width, height, stride))?,
        size,
        size_i32: i32::try_from(size).map_err(|_| invalid_buffer_msg(width, height, stride))?,
    })
}

#[derive(Debug, Clone)]
pub struct Rgba {
    pub width: i32,
    pub height: i32,
    pub pix: Vec<u8>,
}

impl Rgba {
    pub fn try_new(width: i32, height: i32) -> Result<Self, String> {
        Ok(Self {
            width,
            height,
            pix: vec![0; checked_rgba_len(width, height)?],
        })
    }

    pub fn new(width: i32, height: i32) -> Self {
        Self::try_new(width, height).unwrap_or_else(|_| Self {
            width,
            height,
            pix: Vec::new(),
        })
    }

    fn stride(&self) -> usize {
        usize::try_from(self.width.max(0) as u64 * 4).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

// wl_shm formats: 0 = argb8888, 1 = xrgb8888 (both B,G,R,A in memory).
pub fn convert_frame(
    data: &[u8],
    format: u32,
    width: i32,
    height: i32,
    stride: i32,
    transform: i32,
    y_invert: bool,
) -> Result<Rgba, String> {
    if format != 0 && format != 1 {
        return Err(format!("unsupported screencopy buffer format {format}"));
    }
    if width <= 0 || height <= 0 || stride < 0 {
        return Err(format!(
            "invalid screencopy buffer {width}x{height} stride {stride}"
        ));
    }
    let geom = checked_frame_geometry(width as u32, height as u32, stride as u64)?;
    if (data.len() as u64) < geom.size {
        return Err(format!(
            "invalid screencopy buffer {width}x{height} stride {stride}"
        ));
    }
    let mut straight = Rgba::try_new(width, height)?;
    let stride_usize = stride as usize;
    let row_width = (width as usize) * 4;
    for y in 0..height {
        let src_y = if y_invert { height - 1 - y } else { y };
        let row_start = (src_y as usize) * stride_usize;
        let row = &data[row_start..row_start + row_width];
        let dst_start = (y as usize) * straight.stride();
        let dst = &mut straight.pix[dst_start..dst_start + row_width];
        for x in 0..width {
            let s = (x as usize) * 4;
            let d = (x as usize) * 4;
            dst[d] = row[s + 2];
            dst[d + 1] = row[s + 1];
            dst[d + 2] = row[s];
            dst[d + 3] = if format == 0 { row[s + 3] } else { 0xff };
        }
    }
    Ok(apply_transform(straight, transform))
}

pub fn apply_transform(src: Rgba, transform: i32) -> Rgba {
    if transform == 0 {
        return src;
    }
    let mut img = src;
    if transform >= 4 {
        img = flip_horizontal(&img);
    }
    match transform.rem_euclid(4) {
        1 => rotate90_cw(&img),
        2 => rotate180(&img),
        3 => rotate270_cw(&img),
        _ => img,
    }
}

fn pixel_byte_offset(row: i32, col: i32, row_width: i32) -> Option<usize> {
    if row < 0 || col < 0 || row_width < 0 {
        return None;
    }
    (row as usize)
        .checked_mul(row_width as usize)
        .and_then(|v| v.checked_add(col as usize))
        .and_then(|v| v.checked_mul(4))
}

fn remap<F: Fn(i32, i32) -> (i32, i32)>(src: &Rgba, dst_w: i32, dst_h: i32, map_fn: F) -> Rgba {
    let Ok(mut dst) = Rgba::try_new(dst_w, dst_h) else {
        return src.clone();
    };
    if src.width < 0 || src.height < 0 {
        return src.clone();
    }
    for y in 0..src.height {
        for x in 0..src.width {
            let (dx, dy) = map_fn(x, y);
            if dx < 0 || dy < 0 || dx >= dst_w || dy >= dst_h {
                continue;
            }
            let Some(s) = pixel_byte_offset(y, x, src.width) else {
                continue;
            };
            let Some(d) = pixel_byte_offset(dy, dx, dst_w) else {
                continue;
            };
            if let (Some(sp), Some(dp)) = (src.pix.get(s..s + 4), dst.pix.get_mut(d..d + 4)) {
                dp.copy_from_slice(sp);
            }
        }
    }
    dst
}

fn flip_horizontal(src: &Rgba) -> Rgba {
    let (w, h) = (src.width, src.height);
    remap(src, w, h, |x, y| (w - 1 - x, y))
}

fn rotate90_cw(src: &Rgba) -> Rgba {
    let (w, h) = (src.width, src.height);
    remap(src, h, w, |x, y| (h - 1 - y, x))
}

fn rotate180(src: &Rgba) -> Rgba {
    let (w, h) = (src.width, src.height);
    remap(src, w, h, |x, y| (w - 1 - x, h - 1 - y))
}

fn rotate270_cw(src: &Rgba) -> Rgba {
    let (w, h) = (src.width, src.height);
    remap(src, h, w, |x, y| (y, w - 1 - x))
}

pub fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x) as i64;
    let y = a.y.max(b.y) as i64;
    let right = (a.x as i64 + a.width as i64).min(b.x as i64 + b.width as i64);
    let bottom = (a.y as i64 + a.height as i64).min(b.y as i64 + b.height as i64);
    if right <= x || bottom <= y {
        return None;
    }
    let width = (right - x).min(i32::MAX as i64) as i32;
    let height = (bottom - y).min(i32::MAX as i64) as i32;
    Some(Rect {
        x: x as i32,
        y: y as i32,
        width,
        height,
    })
}

fn scaled_round_i64(v: i64, scale: i64) -> i64 {
    match v.checked_mul(scale) {
        Some(p) => p,
        None => {
            if (v < 0) != (scale < 0) {
                i64::MIN
            } else {
                i64::MAX
            }
        }
    }
}

pub fn scaled_round(v: i32, scale: i32) -> i32 {
    scaled_round_i64(v as i64, scale as i64).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

struct Placement {
    img: Rgba,
    dx: i64,
    dy: i64,
}

fn stitch(parts: Vec<Placement>) -> Result<Rgba, String> {
    let mut w: i64 = 0;
    let mut h: i64 = 0;
    for p in &parts {
        let right =
            p.dx.checked_add(p.img.width as i64)
                .ok_or_else(|| "stitched image size overflow".to_string())?;
        let bottom =
            p.dy.checked_add(p.img.height as i64)
                .ok_or_else(|| "stitched image size overflow".to_string())?;
        w = w.max(right);
        h = h.max(bottom);
    }
    let width = i32::try_from(w).map_err(|_| format!("stitched image width {w} out of range"))?;
    let height = i32::try_from(h).map_err(|_| format!("stitched image height {h} out of range"))?;
    let mut canvas = Rgba::try_new(width, height)?;
    // Fill opaque black like Go's draw.Draw over canvas.Bounds().
    for px in canvas.pix.chunks_exact_mut(4) {
        px[3] = 0xff;
    }
    for p in &parts {
        draw_into(&mut canvas, &p.img, p.dx, p.dy);
    }
    Ok(canvas)
}

fn draw_into(dst: &mut Rgba, src: &Rgba, dx: i64, dy: i64) {
    if src.width < 0 || src.height < 0 || dst.width < 0 || dst.height < 0 {
        return;
    }
    for y in 0..src.height {
        let Some(ty) = dy.checked_add(y as i64) else {
            continue;
        };
        if ty < 0 || ty >= dst.height as i64 {
            continue;
        }
        for x in 0..src.width {
            let Some(tx) = dx.checked_add(x as i64) else {
                continue;
            };
            if tx < 0 || tx >= dst.width as i64 {
                continue;
            }
            let Some(s) = pixel_byte_offset(y, x, src.width) else {
                continue;
            };
            let Some(d) = pixel_byte_offset(ty as i32, tx as i32, dst.width) else {
                continue;
            };
            if let (Some(sp), Some(dp)) = (src.pix.get(s..s + 4), dst.pix.get_mut(d..d + 4)) {
                dp.copy_from_slice(sp);
            }
        }
    }
}

pub struct OutputFrame {
    pub name: String,
    pub logical: Rect,
    pub scale: i32,
    pub transform: i32,
    pub img: Rgba,
}

fn physical_crop(frame: &OutputFrame, logical: Rect) -> Option<Rgba> {
    if frame.img.width < 0 || frame.img.height < 0 {
        return None;
    }
    let required = (frame.img.width as u64)
        .checked_mul(frame.img.height as u64)
        .and_then(|pixels| pixels.checked_mul(4))?;
    if (frame.img.pix.len() as u64) < required {
        return None;
    }
    let scale = (if frame.scale <= 0 { 1 } else { frame.scale }) as i64;
    let mut px = scaled_round_i64(logical.x as i64 - frame.logical.x as i64, scale);
    let mut py = scaled_round_i64(logical.y as i64 - frame.logical.y as i64, scale);
    let mut pw = scaled_round_i64(logical.width as i64, scale);
    let mut ph = scaled_round_i64(logical.height as i64, scale);
    let (bw, bh) = (frame.img.width as i64, frame.img.height as i64);
    if px < 0 {
        pw = pw.saturating_add(px);
        px = 0;
    }
    if py < 0 {
        ph = ph.saturating_add(py);
        py = 0;
    }
    if px.saturating_add(pw) > bw {
        pw = bw.saturating_sub(px);
    }
    if py.saturating_add(ph) > bh {
        ph = bh.saturating_sub(py);
    }
    if pw <= 0 || ph <= 0 {
        return None;
    }
    let pw_i32 = i32::try_from(pw).ok()?;
    let ph_i32 = i32::try_from(ph).ok()?;
    let mut crop = Rgba::try_new(pw_i32, ph_i32).ok()?;
    for y in 0..ph_i32 {
        let sy = py.checked_add(y as i64)?;
        for x in 0..pw_i32 {
            let sx = px.checked_add(x as i64)?;
            let s = pixel_byte_offset(sy as i32, sx as i32, frame.img.width)?;
            let d = pixel_byte_offset(y, x, pw_i32)?;
            let sp = frame.img.pix.get(s..s + 4)?;
            let dp = crop.pix.get_mut(d..d + 4)?;
            dp.copy_from_slice(sp);
        }
    }
    Some(crop)
}

pub fn compose_region(frames: &[OutputFrame], region: Rect) -> Result<(Rgba, Vec<String>), String> {
    let mut parts: Vec<Placement> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for frame in frames {
        let Some(inter) = intersect(frame.logical, region) else {
            continue;
        };
        let Some(crop) = physical_crop(frame, inter) else {
            continue;
        };
        let scale = (if frame.scale <= 0 { 1 } else { frame.scale }) as i64;
        parts.push(Placement {
            img: crop,
            dx: scaled_round_i64(inter.x as i64 - region.x as i64, scale),
            dy: scaled_round_i64(inter.y as i64 - region.y as i64, scale),
        });
        names.push(frame.name.clone());
    }
    if parts.is_empty() {
        return Err(format!(
            "region {{{} {} {} {}}} does not intersect any output",
            region.x, region.y, region.width, region.height
        ));
    }
    Ok((stitch(parts)?, names))
}

pub fn compose_all(frames: &[OutputFrame]) -> Result<(Rgba, Vec<String>), String> {
    if frames.is_empty() {
        return Err("no outputs to capture".to_string());
    }
    let mut min_x = frames[0].logical.x;
    let mut min_y = frames[0].logical.y;
    for f in &frames[1..] {
        min_x = min_x.min(f.logical.x);
        min_y = min_y.min(f.logical.y);
    }
    let mut parts: Vec<Placement> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for frame in frames {
        let scale = (if frame.scale <= 0 { 1 } else { frame.scale }) as i64;
        parts.push(Placement {
            img: frame.img.clone(),
            dx: scaled_round_i64(frame.logical.x as i64 - min_x as i64, scale),
            dy: scaled_round_i64(frame.logical.y as i64 - min_y as i64, scale),
        });
        names.push(frame.name.clone());
    }
    Ok((stitch(parts)?, names))
}

pub(crate) fn go_io_error_text(e: &std::io::Error) -> String {
    if let Some(code) = e.raw_os_error() {
        let text = match code {
            1 => "operation not permitted",
            2 => "no such file or directory",
            5 => "input/output error",
            11 => "resource temporarily unavailable",
            13 => "permission denied",
            17 => "file exists",
            20 => "not a directory",
            21 => "is a directory",
            22 => "invalid argument",
            28 => "no space left on device",
            _ => "",
        };
        if !text.is_empty() {
            return text.to_string();
        }
    }
    let text = e.to_string();
    let text = match text.rfind(" (os error ") {
        Some(idx) => &text[..idx],
        None => &text,
    };
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn unpremultiply_channel(c: u8, a: u8) -> u8 {
    let v = ((c as u32 * 0x101 * 0xffff) / (a as u32 * 0x101)) >> 8;
    v.min(255) as u8
}

pub fn encode_png(img: &Rgba) -> Result<Vec<u8>, String> {
    let width =
        u32::try_from(img.width).map_err(|_| format!("encode png: invalid width {}", img.width))?;
    let height = u32::try_from(img.height)
        .map_err(|_| format!("encode png: invalid height {}", img.height))?;
    let mut pix = img.pix.clone();
    for px in pix.chunks_exact_mut(4) {
        let a = px[3];
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            for c in &mut px[..3] {
                *c = unpremultiply_channel(*c, a);
            }
        }
    }
    let mut out: Vec<u8> = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("encode png: {e}"))?;
        writer
            .write_image_data(&pix)
            .map_err(|e| format!("encode png: {e}"))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_frame_rejects_overflow_and_oversize() {
        assert!(convert_frame(&[0u8; 16], 0, i32::MAX, i32::MAX, i32::MAX, 0, false).is_err());
        assert!(convert_frame(&[0u8; 16], 0, 10_000, 10_000, 40_000, 0, false).is_err());
        assert!(convert_frame(&[0u8; 16], 0, 2, 2, i32::MAX, 0, false).is_err());
        assert!(convert_frame(&[0u8; 16], 0, 2, 2, 7, 0, false).is_err());
        assert!(convert_frame(&[0u8; 16], 0, 2, 2, 8, 0, false).is_ok());
    }

    #[test]
    fn intersect_handles_i32_extremes() {
        let a = Rect {
            x: i32::MIN,
            y: 0,
            width: i32::MAX,
            height: 10,
        };
        let b = Rect {
            x: i32::MIN + 1,
            y: 0,
            width: i32::MAX,
            height: 10,
        };
        let got = intersect(a, b).unwrap();
        assert_eq!(got.x, i32::MIN + 1);
        assert_eq!(got.width, i32::MAX - 1);
        let disjoint = Rect {
            x: i32::MAX - 1,
            y: 0,
            width: i32::MAX,
            height: 10,
        };
        assert_eq!(intersect(a, disjoint), None);
    }

    #[test]
    fn unpremultiply_matches_go_png() {
        assert_eq!(unpremultiply_channel(128, 128), 255);
        assert_eq!(unpremultiply_channel(64, 128), 127);
        assert_eq!(unpremultiply_channel(255, 1), 255);
        assert_eq!(unpremultiply_channel(0, 1), 0);
    }

    #[test]
    fn encode_png_zeroes_transparent_rgb() {
        let img = Rgba {
            width: 2,
            height: 1,
            pix: vec![10, 20, 30, 0, 40, 50, 60, 255],
        };
        let png_bytes = encode_png(&img).unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(&png_bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!(info.width, 2);
        assert_eq!(&buf[..8], &[0, 0, 0, 0, 40, 50, 60, 255]);
    }
}
