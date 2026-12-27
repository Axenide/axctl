//! Maps an inhibitor surface as a visible 1x1 transparent overlay layer
//! surface so compositors that only honor inhibitors of visible surfaces
//! (niri, sway) keep the inhibitor active. Ported from Go `surface.go`.

use std::os::fd::{AsFd, FromRawFd};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_region::WlRegion;
use wayland_client::protocol::wl_shm::Format as WlShmFormat;
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::{
    Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1,
};

use crate::Inner;
use crate::wayland::LayerData;

pub(crate) type MappedSurface = (
    Option<ZwlrLayerSurfaceV1>,
    Option<WlBuffer>,
    Option<WlShmPool>,
    Option<WlRegion>,
);

pub(crate) fn map_inhibitor_surface(
    inner: &Arc<Inner>,
    surface: &WlSurface,
) -> Result<MappedSurface, String> {
    let (layer_shell, shm, compositor, qh) = {
        let wl = inner.wl.lock().unwrap();
        (
            wl.layer_shell.clone(),
            wl.shm.clone(),
            wl.compositor.clone(),
            wl.qh.clone(),
        )
    };
    let (Some(layer_shell), Some(shm), Some(qh)) = (layer_shell, shm, qh) else {
        return Err("idle_inhibit not supported by compositor".to_string());
    };

    let buffer_slot: Arc<Mutex<Option<WlBuffer>>> = Arc::new(Mutex::new(None));
    let (mapped_tx, mapped_rx) = std::sync::mpsc::channel::<()>();
    let data = LayerData {
        surface: surface.clone(),
        buffer: buffer_slot.clone(),
        mapped_tx,
        fired: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let layer_surf = layer_shell.get_layer_surface(
        surface,
        None::<&wayland_client::protocol::wl_output::WlOutput>,
        Layer::Overlay,
        "axctl-idle-inhibit".to_string(),
        &qh,
        data,
    );
    layer_surf.set_size(1, 1);
    layer_surf.set_anchor(Anchor::Top | Anchor::Left);
    layer_surf.set_exclusive_zone(-1);
    layer_surf.set_margin(0, 0, 0, 0);
    layer_surf.set_keyboard_interactivity(KeyboardInteractivity::None);

    let mut region: Option<WlRegion> = None;
    if let Some(compositor) = &compositor {
        let created = compositor.create_region(&qh, ());
        surface.set_input_region(Some(&created));
        region = Some(created);
    }

    let fd = memfd_create()?;
    let pool = shm.create_pool(fd.as_fd(), 4, &qh, ());
    drop(fd);
    let buffer = pool.create_buffer(0, 1, 1, 4, WlShmFormat::Argb8888, &qh, ());
    *buffer_slot.lock().unwrap() = Some(buffer.clone());

    // Empty commit: asks the compositor for the initial configure. The
    // configure handler (on the dispatch thread) acks it and commits the
    // transparent buffer.
    surface.commit();

    match mapped_rx.recv_timeout(Duration::from_secs(2)) {
        Ok(()) => Ok((Some(layer_surf), Some(buffer), Some(pool), region)),
        Err(_) => {
            buffer.destroy();
            pool.destroy();
            layer_surf.destroy();
            if let Some(region) = region {
                region.destroy();
            }
            Err("timeout waiting for layer surface configure".to_string())
        }
    }
}

fn memfd_create() -> Result<std::os::fd::OwnedFd, String> {
    let name = std::ffi::CString::new("axctl-idle-inhibit").unwrap();
    let fd = unsafe { libc::memfd_create(name.as_ptr(), 0) };
    if fd < 0 {
        return Err(format!(
            "memfd create failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let owned = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
    let rc = unsafe { libc::ftruncate(fd, 4) };
    if rc != 0 {
        return Err(format!(
            "ftruncate failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(owned)
}
