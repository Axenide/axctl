//! Window surface capture: Hyprland toplevel export first, then the
//! standard ext-image-copy-capture path, ported from Go
//! `pkg/screenshot/window.go` and `export.go`.

use std::os::fd::AsFd;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_shm::WlShm;
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::{
    Event as ExtHandleEvent, ExtForeignToplevelHandleV1,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_list_v1::{
    Event as ExtListEvent, ExtForeignToplevelListV1,
};
use wayland_protocols::ext::image_capture_source::v1::client::ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1;
use wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::{
    Event as ExtFrameEvent, ExtImageCopyCaptureFrameV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::{
    Event as ExtSessionEvent, ExtImageCopyCaptureSessionV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{
    Event as WlrHandleEvent, ZwlrForeignToplevelHandleV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{
    Event as WlrManagerEvent, ZwlrForeignToplevelManagerV1,
};

use crate::image;
use crate::{ERR_NOT_SUPPORTED, Mmap, PumpError, Rgba, memfd_frame, shm_format};

pub mod hyprland_export {
    #![allow(dead_code, non_camel_case_types, unused_unsafe, unused_variables)]
    #![allow(non_upper_case_globals, non_snake_case, unused_imports)]
    #![allow(missing_docs, clippy::all)]

    pub mod client {
        use wayland_client;
        use wayland_client::protocol::*;
        use wayland_protocols_wlr::foreign_toplevel::v1::client::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            use wayland_protocols_wlr::foreign_toplevel::v1::client::__interfaces::*;
            wayland_scanner::generate_interfaces!("protocols/hyprland-toplevel-export-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("protocols/hyprland-toplevel-export-v1.xml");
    }
}

use hyprland_export::client::hyprland_toplevel_export_frame_v1::{
    Event as ExportFrameEvent, HyprlandToplevelExportFrameV1,
};
use hyprland_export::client::hyprland_toplevel_export_manager_v1::HyprlandToplevelExportManagerV1;

const SURFACE_TIMEOUT: Duration = Duration::from_secs(5);

pub fn capture_window_surface(
    window_id: &str,
    app_id: &str,
    title: &str,
    overlay_cursor: bool,
) -> Result<Rgba, String> {
    if let Ok(img) = capture_window_export(app_id, title, overlay_cursor) {
        return Ok(img);
    }
    capture_window_surface_ext(window_id, app_id, title, overlay_cursor)
}

// ---------------------------------------------------------------------
// ext foreign toplevel + image copy capture.

#[derive(Debug, Default)]
struct ToplevelInfo {
    id: u32,
    handle: Option<ExtForeignToplevelHandleV1>,
    identifier: String,
    app_id: String,
    title: String,
}

#[derive(Debug, Default)]
struct SessionState {
    width: u32,
    height: u32,
    formats: Vec<u32>,
    done: bool,
    stopped: bool,
}

#[derive(Debug, Default)]
struct ExtFrameState {
    ready: bool,
    failed: bool,
    transform: u32,
}

struct SurfaceState {
    shm: Option<WlShm>,
    ft_mgr: Option<ExtForeignToplevelImageCaptureSourceManagerV1>,
    copy_mgr: Option<ExtImageCopyCaptureManagerV1>,
    handles: Vec<Arc<Mutex<ToplevelInfo>>>,
}

impl Default for SurfaceState {
    fn default() -> Self {
        Self {
            shm: None,
            ft_mgr: None,
            copy_mgr: None,
            handles: Vec::new(),
        }
    }
}

delegate_noop!(SurfaceState: ignore WlShm);
delegate_noop!(SurfaceState: ignore wayland_client::protocol::wl_shm_pool::WlShmPool);
delegate_noop!(SurfaceState: ignore wayland_client::protocol::wl_buffer::WlBuffer);
delegate_noop!(SurfaceState: ignore ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(SurfaceState: ignore ExtImageCopyCaptureManagerV1);
delegate_noop!(SurfaceState: ignore ExtImageCaptureSourceV1);

impl Dispatch<WlRegistry, ()> for SurfaceState {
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
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "wl_shm" => state.shm = Some(registry.bind(name, 1, qh, ())),
                "ext_foreign_toplevel_list_v1" => {
                    let _: ExtForeignToplevelListV1 = registry.bind(name, 1, qh, ());
                }
                "ext_foreign_toplevel_image_capture_source_manager_v1" => {
                    state.ft_mgr = Some(registry.bind(name, 1, qh, ()));
                }
                "ext_image_copy_capture_manager_v1" => {
                    state.copy_mgr = Some(registry.bind(name, 1, qh, ()));
                }
                _ => {}
            }
        }
        let _ = event;
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for SurfaceState {
    fn event(
        state: &mut Self,
        _proxy: &ExtForeignToplevelListV1,
        event: <ExtForeignToplevelListV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let ExtListEvent::Toplevel { toplevel } = event {
            let id = toplevel.id().protocol_id();
            state.handles.push(Arc::new(Mutex::new(ToplevelInfo {
                id,
                handle: Some(toplevel),
                ..Default::default()
            })));
        }
        let _ = event;
    }

    fn event_created_child(
        opcode: u16,
        qh: &QueueHandle<Self>,
    ) -> Arc<dyn wayland_client::backend::ObjectData> {
        match opcode {
            0 => qh.make_data::<ExtForeignToplevelHandleV1, _>(()),
            _ => panic!("unexpected ext toplevel list child opcode {opcode}"),
        }
    }
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for SurfaceState {
    fn event(
        state: &mut Self,
        proxy: &ExtForeignToplevelHandleV1,
        event: <ExtForeignToplevelHandleV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let id = proxy.id().protocol_id();
        let Some(info) = state
            .handles
            .iter()
            .find(|h| h.lock().unwrap().id == id)
            .cloned()
        else {
            return;
        };
        let mut info = info.lock().unwrap();
        match event {
            ExtHandleEvent::Title { title } => info.title = title,
            ExtHandleEvent::AppId { app_id } => info.app_id = app_id,
            ExtHandleEvent::Identifier { identifier } => info.identifier = identifier,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, Arc<Mutex<SessionState>>> for SurfaceState {
    fn event(
        _state: &mut Self,
        _proxy: &ExtImageCopyCaptureSessionV1,
        event: <ExtImageCopyCaptureSessionV1 as Proxy>::Event,
        data: &Arc<Mutex<SessionState>>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let mut session = data.lock().unwrap();
        match event {
            ExtSessionEvent::BufferSize { width, height } => {
                session.width = width;
                session.height = height;
            }
            ExtSessionEvent::ShmFormat { format } => session.formats.push(format.into()),
            ExtSessionEvent::Done {} => session.done = true,
            ExtSessionEvent::Stopped {} => session.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, Arc<Mutex<ExtFrameState>>> for SurfaceState {
    fn event(
        _state: &mut Self,
        _proxy: &ExtImageCopyCaptureFrameV1,
        event: <ExtImageCopyCaptureFrameV1 as Proxy>::Event,
        data: &Arc<Mutex<ExtFrameState>>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let mut frame = data.lock().unwrap();
        match event {
            ExtFrameEvent::Ready {} => frame.ready = true,
            ExtFrameEvent::Failed { .. } => frame.failed = true,
            ExtFrameEvent::Transform { transform } => frame.transform = transform.into(),
            _ => {}
        }
    }
}

fn match_toplevel(
    cands: &[Arc<Mutex<ToplevelInfo>>],
    window_id: &str,
    app_id: &str,
    title: &str,
) -> Option<Arc<Mutex<ToplevelInfo>>> {
    let tiers: Vec<Box<dyn Fn(&ToplevelInfo) -> bool>> = vec![
        Box::new(|c| !window_id.is_empty() && c.identifier == window_id),
        Box::new(|c| {
            !app_id.is_empty() && !title.is_empty() && c.app_id == app_id && c.title == title
        }),
        Box::new(|c| !title.is_empty() && c.title == title),
    ];
    for tier in &tiers {
        let mut found: Option<Arc<Mutex<ToplevelInfo>>> = None;
        let mut count = 0;
        for c in cands {
            if tier(&c.lock().unwrap()) {
                found = Some(c.clone());
                count += 1;
            }
        }
        if count == 1 {
            return found;
        }
        if count > 1 {
            return None;
        }
    }
    None
}

fn capture_window_surface_ext(
    window_id: &str,
    app_id: &str,
    title: &str,
    overlay_cursor: bool,
) -> Result<Rgba, String> {
    let builder = match connect_surface() {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    let (conn, mut queue, mut state, qh) = builder;
    let Some(target) = match_toplevel(&state.handles, window_id, app_id, title) else {
        return Err(format!("no unambiguous toplevel for window {window_id:?}"));
    };
    let handle = target.lock().unwrap().handle.clone().unwrap();
    let ft_mgr = state.ft_mgr.clone().unwrap();
    let copy_mgr = state.copy_mgr.clone().unwrap();
    let shm = state.shm.clone().unwrap();

    let source = ft_mgr.create_source(&handle, &qh, ());
    let options = if overlay_cursor {
        wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::Options::PaintCursors
    } else {
        wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::Options::empty()
    };
    let session_state = Arc::new(Mutex::new(SessionState::default()));
    let session = copy_mgr.create_session(&source, options, &qh, session_state.clone());
    let _ = conn.flush();

    pump_surface(&mut queue, &mut state, |_s| {
        let s = session_state.lock().unwrap();
        s.done || s.stopped
    })?;
    let (width, height, formats, stopped) = {
        let s = session_state.lock().unwrap();
        (s.width, s.height, s.formats.clone(), s.stopped)
    };
    if stopped {
        session.destroy();
        source.destroy();
        return Err("capture session stopped".to_string());
    }
    let format = formats
        .iter()
        .copied()
        .find(|f| *f == 0 || *f == 1)
        .ok_or_else(|| format!("no supported shm format in {formats:?}"))?;
    if width == 0 || height == 0 {
        session.destroy();
        source.destroy();
        return Err("capture session reported size 0".to_string());
    }

    let stride_u64 = (width as u64).checked_mul(4).ok_or_else(|| {
        format!(
            "invalid screencopy buffer {width}x{height} stride {}",
            width as u64 * 4
        )
    });
    let geom = match stride_u64.and_then(|s| image::checked_frame_geometry(width, height, s)) {
        Ok(g) => g,
        Err(e) => {
            session.destroy();
            source.destroy();
            return Err(e);
        }
    };
    let stride = geom.stride;
    let fd = memfd_frame(geom.size)?;
    let mapped = Mmap::new(
        &fd,
        usize::try_from(geom.size)
            .map_err(|_| format!("screencopy buffer size {} out of range", geom.size))?,
    )?;
    let pool = shm.create_pool(fd.as_fd(), geom.size_i32, &qh, ());
    let buffer = pool.create_buffer(
        0,
        geom.width,
        geom.height,
        stride,
        shm_format(format),
        &qh,
        (),
    );
    let (frame_width, frame_height) = (geom.width, geom.height);
    let frame_state = Arc::new(Mutex::new(ExtFrameState::default()));
    let frame = session.create_frame(&qh, frame_state.clone());
    frame.attach_buffer(&buffer);
    frame.capture();
    let _ = conn.flush();

    let result = pump_surface(&mut queue, &mut state, |_s| {
        let f = frame_state.lock().unwrap();
        let s = session_state.lock().unwrap();
        f.ready || f.failed || s.stopped
    })
    .and_then(|()| {
        let f = frame_state.lock().unwrap();
        let s = session_state.lock().unwrap();
        if f.failed || s.stopped {
            Err("window capture failed".to_string())
        } else {
            image::convert_frame(
                mapped.as_slice(),
                format,
                frame_width,
                frame_height,
                stride,
                f.transform as i32,
                false,
            )
        }
    });

    frame.destroy();
    buffer.destroy();
    pool.destroy();
    drop(mapped);
    session.destroy();
    source.destroy();
    result
}

fn connect_surface() -> Result<
    (
        Connection,
        EventQueue<SurfaceState>,
        SurfaceState,
        QueueHandle<SurfaceState>,
    ),
    String,
> {
    let conn = Connection::connect_to_env().map_err(|e| format!("wayland connect failed: {e}"))?;
    let mut queue = conn.new_event_queue::<SurfaceState>();
    let qh = queue.handle();
    let display = conn.display();
    let mut state = SurfaceState::default();
    let _registry = display.get_registry(&qh, ());
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("wayland registry roundtrip: {e}"))?;
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("wayland toplevel roundtrip: {e}"))?;
    if state.ft_mgr.is_none() || state.copy_mgr.is_none() {
        return Err(format!(
            "{ERR_NOT_SUPPORTED}: compositor does not advertise ext image capture"
        ));
    }
    if state.shm.is_none() {
        return Err(format!(
            "{ERR_NOT_SUPPORTED}: compositor does not advertise wl_shm"
        ));
    }
    Ok((conn, queue, state, qh))
}

fn pump_surface<S>(
    queue: &mut EventQueue<S>,
    state: &mut S,
    cond: impl FnMut(&S) -> bool,
) -> Result<(), String> {
    crate::pump(queue, state, cond, Some(Instant::now() + SURFACE_TIMEOUT)).map_err(|e| match e {
        PumpError::Timeout => "wayland dispatch: i/o timeout".to_string(),
        PumpError::Dispatch(msg) => format!("wayland dispatch: {msg}"),
    })
}

fn pump_export<S>(
    queue: &mut EventQueue<S>,
    state: &mut S,
    cond: impl FnMut(&S) -> bool,
) -> Result<(), String> {
    crate::pump(queue, state, cond, Some(Instant::now() + SURFACE_TIMEOUT)).map_err(|e| match e {
        PumpError::Timeout => "timed out waiting for compositor frame".to_string(),
        PumpError::Dispatch(msg) => msg,
    })
}

// ---------------------------------------------------------------------
// Hyprland toplevel export.

#[derive(Debug, Default)]
struct ExportHandle {
    id: u32,
    handle: Option<ZwlrForeignToplevelHandleV1>,
    app_id: String,
    title: String,
}

#[derive(Debug, Default)]
struct ExportFrameState {
    buffer: Option<crate::BufInfo>,
    failed: bool,
    ready: bool,
    y_invert: bool,
}

struct ExportState {
    shm: Option<WlShm>,
    export_mgr: Option<HyprlandToplevelExportManagerV1>,
    handles: Vec<Arc<Mutex<ExportHandle>>>,
}

impl Default for ExportState {
    fn default() -> Self {
        Self {
            shm: None,
            export_mgr: None,
            handles: Vec::new(),
        }
    }
}

delegate_noop!(ExportState: ignore WlShm);
delegate_noop!(ExportState: ignore wayland_client::protocol::wl_shm_pool::WlShmPool);
delegate_noop!(ExportState: ignore wayland_client::protocol::wl_buffer::WlBuffer);
delegate_noop!(ExportState: ignore HyprlandToplevelExportManagerV1);

impl Dispatch<WlRegistry, ()> for ExportState {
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
                "wl_shm" => state.shm = Some(registry.bind(name, 1, qh, ())),
                "zwlr_foreign_toplevel_manager_v1" => {
                    let ver = version.min(3);
                    let _: ZwlrForeignToplevelManagerV1 = registry.bind(name, ver, qh, ());
                }
                "hyprland_toplevel_export_manager_v1" => {
                    let ver = version.min(2);
                    state.export_mgr = Some(registry.bind(name, ver, qh, ()));
                }
                _ => {}
            }
        }
        let _ = event;
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for ExportState {
    fn event(
        state: &mut Self,
        _proxy: &ZwlrForeignToplevelManagerV1,
        event: <ZwlrForeignToplevelManagerV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let WlrManagerEvent::Toplevel { toplevel } = event {
            let id = toplevel.id().protocol_id();
            state.handles.push(Arc::new(Mutex::new(ExportHandle {
                id,
                handle: Some(toplevel),
                ..Default::default()
            })));
        }
        let _ = event;
    }

    fn event_created_child(
        opcode: u16,
        qh: &QueueHandle<Self>,
    ) -> Arc<dyn wayland_client::backend::ObjectData> {
        match opcode {
            0 => qh.make_data::<ZwlrForeignToplevelHandleV1, _>(()),
            _ => panic!("unexpected wlr toplevel manager child opcode {opcode}"),
        }
    }
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for ExportState {
    fn event(
        state: &mut Self,
        proxy: &ZwlrForeignToplevelHandleV1,
        event: <ZwlrForeignToplevelHandleV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let id = proxy.id().protocol_id();
        let Some(info) = state
            .handles
            .iter()
            .find(|h| h.lock().unwrap().id == id)
            .cloned()
        else {
            return;
        };
        let mut info = info.lock().unwrap();
        match event {
            WlrHandleEvent::Title { title } => info.title = title,
            WlrHandleEvent::AppId { app_id } => info.app_id = app_id,
            _ => {}
        }
    }
}

impl Dispatch<HyprlandToplevelExportFrameV1, Arc<Mutex<ExportFrameState>>> for ExportState {
    fn event(
        _state: &mut Self,
        _proxy: &HyprlandToplevelExportFrameV1,
        event: <HyprlandToplevelExportFrameV1 as Proxy>::Event,
        data: &Arc<Mutex<ExportFrameState>>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let mut frame = data.lock().unwrap();
        match event {
            ExportFrameEvent::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                frame.buffer = Some(crate::BufInfo {
                    format: format.into(),
                    width,
                    height,
                    stride,
                });
            }
            ExportFrameEvent::Flags { flags } => frame.y_invert = Into::<u32>::into(flags) & 1 != 0,
            ExportFrameEvent::Ready { .. } => frame.ready = true,
            ExportFrameEvent::Failed { .. } => frame.failed = true,
            _ => {}
        }
    }
}

fn match_export_handle(
    handles: &[Arc<Mutex<ExportHandle>>],
    app_id: &str,
    title: &str,
) -> Option<Arc<Mutex<ExportHandle>>> {
    let tiers: Vec<Box<dyn Fn(&ExportHandle) -> bool>> = vec![
        Box::new(|h| {
            !app_id.is_empty() && !title.is_empty() && h.app_id == app_id && h.title == title
        }),
        Box::new(|h| !title.is_empty() && h.title == title),
    ];
    for tier in &tiers {
        let mut found: Option<Arc<Mutex<ExportHandle>>> = None;
        let mut count = 0;
        for h in handles {
            if tier(&h.lock().unwrap()) {
                found = Some(h.clone());
                count += 1;
            }
        }
        if count == 1 {
            return found;
        }
        if count > 1 {
            return None;
        }
    }
    None
}

fn capture_window_export(app_id: &str, title: &str, overlay_cursor: bool) -> Result<Rgba, String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("wayland connect failed: {e}"))?;
    let mut queue = conn.new_event_queue::<ExportState>();
    let qh = queue.handle();
    let display = conn.display();
    let mut state = ExportState::default();
    let _registry = display.get_registry(&qh, ());
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("wayland registry roundtrip: {e}"))?;
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("wayland toplevel roundtrip: {e}"))?;
    if state.export_mgr.is_none() {
        return Err(format!(
            "{ERR_NOT_SUPPORTED}: compositor does not advertise hyprland_toplevel_export_manager_v1"
        ));
    }
    if state.shm.is_none() {
        return Err(format!(
            "{ERR_NOT_SUPPORTED}: compositor does not advertise wl_shm"
        ));
    }
    let Some(target) = match_export_handle(&state.handles, app_id, title) else {
        return Err(format!("no unambiguous toplevel for window {title:?}"));
    };
    let handle = target.lock().unwrap().handle.clone().unwrap();
    let export_mgr = state.export_mgr.clone().unwrap();
    let shm = state.shm.clone().unwrap();

    let overlay: i32 = if overlay_cursor { 1 } else { 0 };
    let frame_state = Arc::new(Mutex::new(ExportFrameState::default()));
    let frame = export_mgr.capture_toplevel_with_wlr_toplevel_handle(
        overlay,
        &handle,
        &qh,
        frame_state.clone(),
    );
    let _ = conn.flush();

    pump_export(&mut queue, &mut state, |_s| {
        let f = frame_state.lock().unwrap();
        f.buffer.is_some() || f.failed
    })?;
    let (buf_info, y_invert) = {
        let f = frame_state.lock().unwrap();
        if f.failed {
            frame.destroy();
            return Err("export capture failed".to_string());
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
    let pool = shm.create_pool(fd.as_fd(), geom.size_i32, &qh, ());
    let buffer: WlBuffer = pool.create_buffer(
        0,
        geom.width,
        geom.height,
        geom.stride,
        shm_format(buf_info.format),
        &qh,
        (),
    );
    let (frame_width, frame_height, frame_stride) = (geom.width, geom.height, geom.stride);
    frame.copy(&buffer, 1);
    let _ = conn.flush();

    let result = pump_export(&mut queue, &mut state, |_s| {
        let f = frame_state.lock().unwrap();
        f.ready || f.failed
    })
    .and_then(|()| {
        let f = frame_state.lock().unwrap();
        if f.failed {
            Err("export copy failed".to_string())
        } else {
            image::convert_frame(
                mapped.as_slice(),
                buf_info.format,
                frame_width,
                frame_height,
                frame_stride,
                0,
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

// Keep WlOutput referenced for the shared output type documentation.
#[allow(dead_code)]
fn _unused(_: Option<WlOutput>) {}
