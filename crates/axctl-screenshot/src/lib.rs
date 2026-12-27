//! Screenshot service: wlr-screencopy monitor/region/all capture plus
//! window capture (Hyprland toplevel export, ext-image-copy-capture and
//! crop fallback), ported from Go `pkg/screenshot`.

pub mod image;
pub mod window;

use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_shm::{Format as WlShmFormat, WlShm};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_frame_v1::{
    Event as FrameEvent, ZwlrScreencopyFrameV1,
};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;

pub use image::{OutputFrame, Rect, Rgba};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Monitor,
    Region,
    All,
    Window,
}

#[derive(Debug, Clone)]
pub struct Request {
    pub mode: Mode,
    pub monitor: String,
    pub region: Rect,
    pub window_id: String,
    pub window_title: String,
    pub window_app_id: String,
    pub window_hidden: bool,
    pub overlay_cursor: bool,
}

#[derive(Debug, Serialize)]
pub struct Result_ {
    #[serde(skip)]
    pub png: Vec<u8>,
    pub width: i32,
    pub height: i32,
    pub monitor: String,
    pub outputs: Option<Vec<String>>,
    #[serde(rename = "windowSource", skip_serializing_if = "String::is_empty")]
    pub window_source: String,
}

pub const ERR_NOT_SUPPORTED: &str = "feature not supported on this compositor";

pub struct Service {}

impl Service {
    pub fn new() -> Self {
        Self {}
    }

    pub fn capture(&self, req: &Request) -> Result<Result_, String> {
        match req.mode {
            Mode::Monitor => {
                if req.monitor.is_empty() {
                    return Err("monitor name is required".to_string());
                }
            }
            Mode::Region | Mode::Window => {
                if req.region.width <= 0 || req.region.height <= 0 {
                    return Err("region width and height must be positive".to_string());
                }
            }
            Mode::All => {}
        }

        let mut window_source = "";
        if req.mode == Mode::Window {
            window_source = "crop";
            match window::capture_window_surface(
                &req.window_id,
                &req.window_app_id,
                &req.window_title,
                req.overlay_cursor,
            ) {
                Ok(img) => {
                    return encode_result(img, String::new(), None, "surface".to_string());
                }
                Err(err) => {
                    if req.window_hidden {
                        return Err(format!(
                            "window is not visible and surface capture unavailable: {err}"
                        ));
                    }
                }
            }
        }

        let conn = connect(req.overlay_cursor)?;
        let (img, monitor, outputs) = match req.mode {
            Mode::Monitor => {
                let Some(frame) = conn
                    .frames
                    .iter()
                    .find(|f| f.name == req.monitor)
                    .cloned_frame()
                else {
                    let available = conn.names().join(" ");
                    return Err(format!(
                        "monitor {:?} not found (available: [{available}])",
                        req.monitor
                    ));
                };
                let name = frame.name.clone();
                (frame.img.clone(), name.clone(), Some(vec![name]))
            }
            Mode::All => {
                let (img, names) = image::compose_all(&conn.frames)?;
                (img, String::new(), Some(names))
            }
            Mode::Region | Mode::Window => {
                let (img, names) = image::compose_region(&conn.frames, req.region)?;
                (img, String::new(), Some(names))
            }
        };
        encode_result(img, monitor, outputs, window_source.to_string())
    }
}

trait ClonedFrame {
    fn cloned_frame(&self) -> Option<OutputFrame>;
}

impl ClonedFrame for Option<&OutputFrame> {
    fn cloned_frame(&self) -> Option<OutputFrame> {
        self.map(|f| OutputFrame {
            name: f.name.clone(),
            logical: f.logical,
            scale: f.scale,
            transform: f.transform,
            img: f.img.clone(),
        })
    }
}

fn encode_result(
    img: Rgba,
    monitor: String,
    outputs: Option<Vec<String>>,
    window_source: String,
) -> Result<Result_, String> {
    let (width, height) = (img.width, img.height);
    let png = image::encode_png(&img)?;
    Ok(Result_ {
        png,
        width,
        height,
        monitor,
        outputs,
        window_source,
    })
}

// ---------------------------------------------------------------------
// Generic event pumping (mirrors Go pumpDisplay* helpers).

pub(crate) enum PumpError {
    Timeout,
    Dispatch(String),
}

pub(crate) fn pump<S>(
    queue: &mut EventQueue<S>,
    state: &mut S,
    mut cond: impl FnMut(&S) -> bool,
    deadline: Option<Instant>,
) -> Result<(), PumpError> {
    use std::os::fd::AsFd as _;
    loop {
        queue
            .dispatch_pending(state)
            .map_err(|e| PumpError::Dispatch(e.to_string()))?;
        if cond(state) {
            return Ok(());
        }
        if let Some(deadline) = deadline {
            if Instant::now() >= deadline {
                return Err(PumpError::Timeout);
            }
        }
        queue
            .flush()
            .map_err(|e| PumpError::Dispatch(e.to_string()))?;
        let Some(read_guard) = queue.prepare_read() else {
            continue;
        };
        let mut pfd = libc::pollfd {
            fd: queue.as_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, 100) };
        if rc > 0 && pfd.revents & libc::POLLIN != 0 {
            read_guard
                .read()
                .map_err(|e| PumpError::Dispatch(e.to_string()))?;
        } else {
            drop(read_guard);
        }
    }
}

// ---------------------------------------------------------------------
// wlr-screencopy connection.

#[derive(Debug, Default)]
pub(crate) struct OutputInfo {
    pub proxy: Option<WlOutput>,
    pub name: String,
    pub mode_w: i32,
    pub mode_h: i32,
    pub transform: i32,
    pub scale: i32,
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct BufInfo {
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
}

#[derive(Debug, Default)]
pub(crate) struct FrameState {
    pub buffer: Option<BufInfo>,
    pub failed: bool,
    pub ready: bool,
    pub y_invert: bool,
}

pub(crate) struct ScreencopyState {
    pub shm: Option<WlShm>,
    pub manager: Option<ZwlrScreencopyManagerV1>,
    pub manager_version: u32,
    pub outputs: Vec<Arc<Mutex<OutputInfo>>>,
}

impl Default for ScreencopyState {
    fn default() -> Self {
        Self {
            shm: None,
            manager: None,
            manager_version: 0,
            outputs: Vec::new(),
        }
    }
}

delegate_noop!(ScreencopyState: ignore WlShm);
delegate_noop!(ScreencopyState: ignore wayland_client::protocol::wl_shm_pool::WlShmPool);
delegate_noop!(ScreencopyState: ignore wayland_client::protocol::wl_buffer::WlBuffer);
delegate_noop!(ScreencopyState: ignore ZwlrScreencopyManagerV1);

impl Dispatch<WlRegistry, ()> for ScreencopyState {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: <WlRegistry as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use wayland_client::protocol::wl_registry::Event;
        if let Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_shm" => {
                    state.shm = Some(registry.bind(name, 1, qh, ()));
                }
                "wl_output" => {
                    let ver = version.min(4);
                    let info = Arc::new(Mutex::new(OutputInfo {
                        scale: 1,
                        ..Default::default()
                    }));
                    let out: WlOutput = registry.bind(name, ver, qh, info.clone());
                    info.lock().unwrap().proxy = Some(out);
                    state.outputs.push(info);
                }
                "zwlr_screencopy_manager_v1" => {
                    let ver = version.min(2);
                    state.manager_version = ver;
                    state.manager = Some(registry.bind(name, ver, qh, ()));
                }
                _ => {}
            }
        }
        let _ = event;
    }
}

impl Dispatch<WlOutput, Arc<Mutex<OutputInfo>>> for ScreencopyState {
    fn event(
        _state: &mut Self,
        _proxy: &WlOutput,
        event: <WlOutput as Proxy>::Event,
        data: &Arc<Mutex<OutputInfo>>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use wayland_client::protocol::wl_output::Event;
        let mut info = data.lock().unwrap();
        match event {
            Event::Geometry {
                x, y, transform, ..
            } => {
                info.x = x;
                info.y = y;
                info.transform = Into::<u32>::into(transform) as i32;
            }
            Event::Mode {
                flags,
                width,
                height,
                ..
            } => {
                if Into::<u32>::into(flags) & 1 != 0 {
                    info.mode_w = width;
                    info.mode_h = height;
                }
            }
            Event::Scale { factor } => {
                if factor > 0 {
                    info.scale = factor;
                }
            }
            Event::Name { name } => {
                info.name = name;
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, Arc<Mutex<FrameState>>> for ScreencopyState {
    fn event(
        _state: &mut Self,
        _proxy: &ZwlrScreencopyFrameV1,
        event: <ZwlrScreencopyFrameV1 as Proxy>::Event,
        data: &Arc<Mutex<FrameState>>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let mut frame = data.lock().unwrap();
        match event {
            FrameEvent::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                frame.buffer = Some(BufInfo {
                    format: format.into(),
                    width,
                    height,
                    stride,
                });
            }
            FrameEvent::Flags { flags } => {
                frame.y_invert = Into::<u32>::into(flags) & 1 != 0;
            }
            FrameEvent::Ready { .. } => frame.ready = true,
            FrameEvent::Failed { .. } => frame.failed = true,
            _ => {}
        }
    }
}

pub(crate) struct OutputState {
    pub proxy: WlOutput,
    pub name: String,
    pub logical: Rect,
    pub scale: i32,
    pub transform: i32,
}

pub(crate) struct ScreencopyConnection {
    pub frames: Vec<OutputFrame>,
}

impl ScreencopyConnection {
    pub fn names(&self) -> Vec<String> {
        self.frames.iter().map(|f| f.name.clone()).collect()
    }
}

fn logical_dimension(physical: i32, scale: i32) -> i32 {
    if scale <= 0 {
        return physical;
    }
    ((physical as i64 + scale as i64 / 2) / scale as i64).clamp(i32::MIN as i64, i32::MAX as i64)
        as i32
}

pub(crate) fn connect(overlay_cursor: bool) -> Result<ScreencopyConnection, String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("wayland connect failed: {e}"))?;
    let mut queue = conn.new_event_queue::<ScreencopyState>();
    let qh = queue.handle();
    let display = conn.display();
    let mut state = ScreencopyState::default();
    let _registry = display.get_registry(&qh, ());
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("wayland registry roundtrip: {e}"))?;
    if state.manager.is_none() {
        return Err(format!(
            "{ERR_NOT_SUPPORTED}: compositor does not advertise zwlr_screencopy_manager_v1"
        ));
    }
    if state.shm.is_none() {
        return Err(format!(
            "{ERR_NOT_SUPPORTED}: compositor does not advertise wl_shm"
        ));
    }
    if state.outputs.is_empty() {
        return Err("no outputs advertised by compositor".to_string());
    }
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("wayland output roundtrip: {e}"))?;

    let manager = state.manager.clone().unwrap();
    let shm = state.shm.clone().unwrap();
    let mut outputs: Vec<OutputState> = Vec::new();
    for info in &state.outputs {
        let info = info.lock().unwrap();
        if info.mode_w <= 0 || info.mode_h <= 0 {
            return Err(format!("output {:?} reported no current mode", info.name));
        }
        let scale = if info.scale <= 0 { 1 } else { info.scale };
        outputs.push(OutputState {
            proxy: info.proxy.clone().unwrap(),
            name: info.name.clone(),
            logical: Rect {
                x: info.x,
                y: info.y,
                width: logical_dimension(info.mode_w, scale),
                height: logical_dimension(info.mode_h, scale),
            },
            scale,
            transform: info.transform,
        });
    }

    let overlay: i32 = if overlay_cursor { 1 } else { 0 };
    let mut frames: Vec<OutputFrame> = Vec::new();
    for out in &outputs {
        let img = capture_output(
            &conn, &mut queue, &mut state, &qh, &manager, &shm, overlay, out,
        )?;
        frames.push(OutputFrame {
            name: out.name.clone(),
            logical: out.logical,
            scale: out.scale,
            transform: out.transform,
            img,
        });
    }
    Ok(ScreencopyConnection { frames })
}

fn capture_output(
    conn: &Connection,
    queue: &mut EventQueue<ScreencopyState>,
    state: &mut ScreencopyState,
    qh: &QueueHandle<ScreencopyState>,
    manager: &ZwlrScreencopyManagerV1,
    shm: &WlShm,
    overlay_cursor: i32,
    out: &OutputState,
) -> Result<Rgba, String> {
    let frame_state = Arc::new(Mutex::new(FrameState::default()));
    let frame = manager.capture_output(overlay_cursor, &out.proxy, qh, frame_state.clone());
    let _ = conn.flush();

    pump(
        queue,
        state,
        |s| {
            let _ = s;
            let f = frame_state.lock().unwrap();
            f.buffer.is_some() || f.failed
        },
        None,
    )
    .map_err(|e| match e {
        PumpError::Timeout => "timed out waiting for compositor frame".to_string(),
        PumpError::Dispatch(msg) => msg,
    })?;

    let (buf_info, y_invert) = {
        let f = frame_state.lock().unwrap();
        if f.failed {
            frame.destroy();
            return Err("screencopy capture failed".to_string());
        }
        (f.buffer.unwrap(), f.y_invert)
    };

    let geom =
        image::checked_frame_geometry(buf_info.width, buf_info.height, buf_info.stride as u64)?;
    let fd = memfd_frame(geom.size)?;
    let mapped = Mmap::new(
        &fd,
        usize::try_from(geom.size)
            .map_err(|_| format!("screencopy buffer size {} out of range", geom.size))?,
    )?;
    let pool = shm.create_pool(fd.as_fd(), geom.size_i32, qh, ());
    let buffer = pool.create_buffer(
        0,
        geom.width,
        geom.height,
        geom.stride,
        shm_format(buf_info.format),
        qh,
        (),
    );
    let (frame_width, frame_height, frame_stride) = (geom.width, geom.height, geom.stride);
    frame.copy(&buffer);
    let _ = conn.flush();
    let result = pump(
        queue,
        state,
        |_s| {
            let f = frame_state.lock().unwrap();
            f.ready || f.failed
        },
        None,
    )
    .map_err(|e| match e {
        PumpError::Timeout => "timed out waiting for compositor frame".to_string(),
        PumpError::Dispatch(msg) => msg,
    })
    .and_then(|()| {
        let f = frame_state.lock().unwrap();
        if f.failed {
            Err("screencopy copy failed".to_string())
        } else {
            image::convert_frame(
                mapped.as_slice(),
                buf_info.format,
                frame_width,
                frame_height,
                frame_stride,
                out.transform,
                y_invert,
            )
        }
    });
    buffer.destroy();
    pool.destroy();
    drop(mapped);
    frame.destroy();
    result
}

pub(crate) fn shm_format(format: u32) -> WlShmFormat {
    match format {
        1 => WlShmFormat::Xrgb8888,
        _ => WlShmFormat::Argb8888,
    }
}

pub(crate) fn memfd_frame(size: u64) -> Result<OwnedFd, String> {
    let size_i64 = i64::try_from(size).map_err(|_| format!("memfd size {size} out of range"))?;
    let name = std::ffi::CString::new("axctl-screenshot").unwrap();
    let fd = unsafe { libc::memfd_create(name.as_ptr(), 0) };
    if fd < 0 {
        return Err(format!(
            "memfd create failed: {}",
            go_io_error(&std::io::Error::last_os_error())
        ));
    }
    let owned = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
    if unsafe { libc::ftruncate(fd, size_i64 as libc::off_t) } != 0 {
        return Err(format!(
            "memfd resize failed: {}",
            go_io_error(&std::io::Error::last_os_error())
        ));
    }
    Ok(owned)
}

pub(crate) struct Mmap {
    ptr: *mut libc::c_void,
    len: usize,
}

impl Mmap {
    pub fn new(fd: &OwnedFd, len: usize) -> Result<Self, String> {
        use std::os::fd::AsRawFd;
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(format!(
                "mmap frame buffer failed: {}",
                go_io_error(&std::io::Error::last_os_error())
            ));
        }
        Ok(Self { ptr, len })
    }
}

impl Mmap {
    pub fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr as *const u8, self.len) }
    }
}

impl Drop for Mmap {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.ptr, self.len) };
    }
}

fn go_io_error(e: &std::io::Error) -> String {
    crate::image::go_io_error_text(e)
}

impl Default for Service {
    fn default() -> Self {
        Self::new()
    }
}
