//! Pixel conversion and composition ported from Go
//! `pkg/screenshot/image.go`.

#[derive(Debug, Clone)]
pub struct Rgba {
    pub width: i32,
    pub height: i32,
    pub pix: Vec<u8>,
}

impl Rgba {
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            width,
            height,
            pix: vec![0; (width.max(0) * height.max(0) * 4) as usize],
        }
    }

    fn stride(&self) -> usize {
        (self.width.max(0) * 4) as usize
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
    if width <= 0 || height <= 0 || stride < width * 4 || data.len() < (stride * height) as usize {
        return Err(format!(
            "invalid screencopy buffer {width}x{height} stride {stride}"
        ));
    }
    let mut straight = Rgba::new(width, height);
    for y in 0..height {
        let src_y = if y_invert { height - 1 - y } else { y };
        let row = &data[(src_y * stride) as usize..];
        let dst_start = (y as usize) * straight.stride();
        let dst = &mut straight.pix[dst_start..dst_start + (width * 4) as usize];
        for x in 0..width {
            let s = (x * 4) as usize;
            let d = (x * 4) as usize;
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

fn remap<F: Fn(i32, i32) -> (i32, i32)>(src: &Rgba, dst_w: i32, dst_h: i32, map_fn: F) -> Rgba {
    let mut dst = Rgba::new(dst_w, dst_h);
    for y in 0..src.height {
        for x in 0..src.width {
            let (dx, dy) = map_fn(x, y);
            let s = ((y * src.width + x) * 4) as usize;
            let d = ((dy * dst_w + dx) * 4) as usize;
            dst.pix[d..d + 4].copy_from_slice(&src.pix[s..s + 4]);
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
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    if right <= x || bottom <= y {
        return None;
    }
    Some(Rect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

pub fn scaled_round(v: i32, scale: i32) -> i32 {
    (v as f64 * scale as f64).round() as i32
}

struct Placement {
    img: Rgba,
    dx: i32,
    dy: i32,
}

fn stitch(parts: Vec<Placement>) -> Rgba {
    let mut w = 0;
    let mut h = 0;
    for p in &parts {
        w = w.max(p.dx + p.img.width);
        h = h.max(p.dy + p.img.height);
    }
    let mut canvas = Rgba::new(w, h);
    // Fill opaque black like Go's draw.Draw over canvas.Bounds().
    for px in canvas.pix.chunks_exact_mut(4) {
        px[3] = 0xff;
    }
    for p in &parts {
        draw_into(&mut canvas, &p.img, p.dx, p.dy);
    }
    canvas
}

fn draw_into(dst: &mut Rgba, src: &Rgba, dx: i32, dy: i32) {
    for y in 0..src.height {
        let ty = dy + y;
        if ty < 0 || ty >= dst.height {
            continue;
        }
        for x in 0..src.width {
            let tx = dx + x;
            if tx < 0 || tx >= dst.width {
                continue;
            }
            let s = ((y * src.width + x) * 4) as usize;
            let d = ((ty * dst.width + tx) * 4) as usize;
            dst.pix[d..d + 4].copy_from_slice(&src.pix[s..s + 4]);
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
    let scale = if frame.scale <= 0 { 1 } else { frame.scale };
    let mut px = scaled_round(logical.x - frame.logical.x, scale);
    let mut py = scaled_round(logical.y - frame.logical.y, scale);
    let mut pw = scaled_round(logical.width, scale);
    let mut ph = scaled_round(logical.height, scale);
    let (bw, bh) = (frame.img.width, frame.img.height);
    if px < 0 {
        pw += px;
        px = 0;
    }
    if py < 0 {
        ph += py;
        py = 0;
    }
    if px + pw > bw {
        pw = bw - px;
    }
    if py + ph > bh {
        ph = bh - py;
    }
    if pw <= 0 || ph <= 0 {
        return None;
    }
    let mut crop = Rgba::new(pw, ph);
    for y in 0..ph {
        let sy = py + y;
        for x in 0..pw {
            let sx = px + x;
            let s = ((sy * bw + sx) * 4) as usize;
            let d = ((y * pw + x) * 4) as usize;
            crop.pix[d..d + 4].copy_from_slice(&frame.img.pix[s..s + 4]);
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
        let scale = if frame.scale <= 0 { 1 } else { frame.scale };
        parts.push(Placement {
            img: crop,
            dx: scaled_round(inter.x - region.x, scale),
            dy: scaled_round(inter.y - region.y, scale),
        });
        names.push(frame.name.clone());
    }
    if parts.is_empty() {
        return Err(format!(
            "region {{{} {} {} {}}} does not intersect any output",
            region.x, region.y, region.width, region.height
        ));
    }
    Ok((stitch(parts), names))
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
        let scale = if frame.scale <= 0 { 1 } else { frame.scale };
        parts.push(Placement {
            img: frame.img.clone(),
            dx: scaled_round(frame.logical.x - min_x, scale),
            dy: scaled_round(frame.logical.y - min_y, scale),
        });
        names.push(frame.name.clone());
    }
    Ok((stitch(parts), names))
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

pub fn encode_png(img: &Rgba) -> Result<Vec<u8>, String> {
    let mut out: Vec<u8> = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, img.width as u32, img.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("encode png: {e}"))?;
        writer
            .write_image_data(&img.pix)
            .map_err(|e| format!("encode png: {e}"))?;
    }
    Ok(out)
}
