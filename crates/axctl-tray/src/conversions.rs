use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use sha2::Digest;
use zbus::wire::{OwnedVariant, Variant};

use super::MenuItem;
use crate::Core;

#[derive(Debug, Clone, Default)]
pub struct IconPixmap {
    pub width: i32,
    pub height: i32,
    pub data: Vec<u8>,
}

/// Unwraps nested variants: values taken from parsed menu-node
/// dictionaries arrive as `Variant::Variant(inner)`.
fn variant_inner(value: &OwnedVariant) -> &Variant<'_> {
    let mut inner = &**value;
    while let Variant::Variant(next) = inner {
        inner = next;
    }
    inner
}

pub(crate) fn variant_string(value: Option<&OwnedVariant>, fallback: &str) -> String {
    match value.map(variant_inner) {
        Some(Variant::Str(s)) => s.to_string(),
        _ => fallback.to_string(),
    }
}

pub(crate) fn variant_object_path(value: Option<&OwnedVariant>) -> String {
    match value.map(variant_inner) {
        Some(Variant::ObjectPath(p)) => p.to_string(),
        _ => String::new(),
    }
}

pub(crate) fn variant_bool(value: Option<&OwnedVariant>) -> bool {
    matches!(value.map(variant_inner), Some(Variant::Bool(true)))
}

pub(crate) fn variant_bool_default(value: Option<&OwnedVariant>, fallback: bool) -> bool {
    match value.map(variant_inner) {
        Some(Variant::Bool(b)) => *b,
        _ => fallback,
    }
}

pub(crate) fn variant_i32(value: Option<&OwnedVariant>) -> i32 {
    match value.map(variant_inner) {
        Some(Variant::I32(v)) => *v,
        _ => 0,
    }
}

pub(crate) fn variant_bytes(value: Option<&OwnedVariant>) -> Result<String, String> {
    use base64::Engine;
    let Some(Variant::Array(array)) = value.map(variant_inner) else {
        return Err("invalid menu icon data".to_string());
    };
    let mut data: Vec<u8> = Vec::with_capacity(array.len());
    for item in array.inner() {
        match item {
            Variant::U8(b) => data.push(*b),
            _ => return Err("invalid menu icon data".to_string()),
        }
    }
    if data.is_empty() || data.len() > 4 * 1024 * 1024 {
        return Err("invalid menu icon size".to_string());
    }
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&data)
    ))
}

pub(crate) fn save_pixmap_variant(core: &Core, value: &Variant<'_>) -> Result<String, String> {
    let pixmaps = parse_pixmaps(value)?;
    save_pixmap(core, pixmaps)
}

pub(crate) fn parse_pixmaps(value: &Variant<'_>) -> Result<Vec<IconPixmap>, String> {
    let Variant::Array(array) = value else {
        return Err("invalid icon pixmap data".to_string());
    };
    let mut pixmaps = Vec::with_capacity(array.len());
    for item in array.inner() {
        let Variant::Structure(fields) = item else {
            return Err("invalid icon pixmap data".to_string());
        };
        let field = fields.fields();
        if field.len() != 3 {
            return Err("invalid icon pixmap data".to_string());
        }
        let width = match &field[0] {
            Variant::I32(v) => *v,
            _ => return Err("invalid icon pixmap width".to_string()),
        };
        let height = match &field[1] {
            Variant::I32(v) => *v,
            _ => return Err("invalid icon pixmap height".to_string()),
        };
        let Variant::Array(bytes) = &field[2] else {
            return Err("invalid icon pixmap data".to_string());
        };
        let mut data = Vec::with_capacity(bytes.len());
        for byte in bytes.inner() {
            match byte {
                Variant::U8(b) => data.push(*b),
                _ => return Err("invalid icon pixmap data byte".to_string()),
            }
        }
        pixmaps.push(IconPixmap {
            width,
            height,
            data,
        });
    }
    Ok(pixmaps)
}

pub(crate) fn save_pixmap(core: &Core, mut pixmaps: Vec<IconPixmap>) -> Result<String, String> {
    if pixmaps.is_empty() {
        return Err("no icon pixmaps".to_string());
    }
    pixmaps.sort_by(|a, b| {
        (b.width as i64 * b.height as i64).cmp(&(a.width as i64 * a.height as i64))
    });
    let pixmap = &pixmaps[0];
    if pixmap.width < 1
        || pixmap.height < 1
        || pixmap.width > 2048
        || pixmap.height > 2048
        || pixmap.width as i64 * pixmap.height as i64 * 4 > 16 * 1024 * 1024
        || (pixmap.data.len() as i64) < pixmap.width as i64 * pixmap.height as i64 * 4
    {
        return Err("invalid icon pixmap dimensions".to_string());
    }
    // Pixmap bytes are ARGB32 in memory order: A, R, G, B per pixel.
    let mut rgba: Vec<u8> = Vec::with_capacity(pixmap.data.len());
    for pixel in
        pixmap.data[..(pixmap.width as i64 * pixmap.height as i64 * 4) as usize].chunks_exact(4)
    {
        rgba.extend_from_slice(&[pixel[1], pixel[2], pixel[3], pixel[0]]);
    }
    let mut encoded: Vec<u8> = Vec::new();
    {
        let mut encoder =
            png::Encoder::new(&mut encoded, pixmap.width as u32, pixmap.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
    }
    let hash: [u8; 32] = sha2::Sha256::digest(&encoded).into();
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&core.cache_dir)
        .map_err(|e| e.to_string())?;
    let path = core.cache_dir.join(format!("{}.png", hex::encode(hash)));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| e.to_string())?;
    file.write_all(&encoded).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

pub(crate) fn resolve_theme_icon(theme_path: &str, name: &str) -> String {
    if !Path::new(theme_path).is_absolute()
        || name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\'])
    {
        return String::new();
    }
    let names: Vec<String> = match Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
        .as_str()
    {
        "png" | "svg" | "xpm" => vec![name.to_string()],
        _ => vec![
            format!("{name}.png"),
            format!("{name}.svg"),
            format!("{name}.xpm"),
        ],
    };
    let root = PathBuf::from(theme_path);
    let Ok(root_canonical) = root.canonicalize() else {
        return String::new();
    };
    let find = |dir: &Path| -> String {
        for candidate_name in &names {
            let candidate = dir.join(candidate_name);
            if let Ok(resolved) = candidate.canonicalize() {
                let is_file = resolved.is_file();
                if is_file && resolved.starts_with(&root_canonical) {
                    return candidate.to_string_lossy().into_owned();
                }
            }
        }
        String::new()
    };
    let direct = find(&root);
    if !direct.is_empty() {
        return direct;
    }
    for size in [
        "32x32", "24x24", "22x22", "16x16", "48x48", "64x64", "128x128", "256x256", "scalable",
    ] {
        for category in ["status", "apps"] {
            let found = find(&root.join("hicolor").join(size).join(category));
            if !found.is_empty() {
                return found;
            }
        }
    }
    String::new()
}

pub(crate) fn menu_children(children: &[OwnedVariant]) -> Vec<MenuItem> {
    let mut result = Vec::new();
    for child in children {
        let Some(node) = parse_menu_node(child) else {
            continue;
        };
        let mut item = menu_node_to_item(&node);
        item.children = menu_children(&node.children);
        if item.visible {
            result.push(item);
        }
    }
    result
}

pub(crate) struct MenuNode {
    pub id: i32,
    pub properties: HashMap<String, OwnedVariant>,
    pub children: Vec<OwnedVariant>,
}

pub(crate) fn parse_menu_node(value: &OwnedVariant) -> Option<MenuNode> {
    // Elements of an `av` arrive wrapped as Variant::Variant(Structure).
    let mut node = &**value;
    while let Variant::Variant(inner) = node {
        node = inner;
    }
    let Variant::Structure(structure) = node else {
        return None;
    };
    let fields = structure.fields();
    if fields.len() != 3 {
        return None;
    }
    let id = match &fields[0] {
        Variant::I32(v) => *v,
        _ => return None,
    };
    let Variant::Dict(dict) = &fields[1] else {
        return None;
    };
    let mut properties: HashMap<String, OwnedVariant> = HashMap::new();
    for (key, val) in dict.iter() {
        if let Variant::Str(k) = key {
            properties.insert(k.to_string(), val.clone().try_into_owned().ok()?);
        }
    }
    let Variant::Array(children) = &fields[2] else {
        return None;
    };
    let children: Vec<OwnedVariant> = children
        .inner()
        .iter()
        .map(|c| c.clone().try_into_owned())
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    Some(MenuNode {
        id,
        properties,
        children,
    })
}

fn menu_node_to_item(node: &MenuNode) -> MenuItem {
    let get = |key: &str| node.properties.get(key);
    MenuItem {
        id: node.id,
        label: variant_string(get("label"), ""),
        enabled: variant_bool_default(get("enabled"), true),
        visible: variant_bool_default(get("visible"), true),
        icon_name: variant_string(get("icon-name"), ""),
        icon_data: variant_bytes(get("icon-data")).unwrap_or_default(),
        menu_type: variant_string(get("type"), ""),
        toggle_type: variant_string(get("toggle-type"), ""),
        toggle_state: variant_i32(get("toggle-state")),
        children: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixmap_validation() {
        let core = Core {
            state: std::sync::Mutex::new(crate::State {
                status: String::new(),
                items: Default::default(),
                refs: Default::default(),
                hosts: Default::default(),
                owns_watcher: false,
                watcher_owner: String::new(),
                closed: false,
            }),
            listeners: Default::default(),
            next_listener: std::sync::atomic::AtomicU64::new(1),
            cache_dir: std::env::temp_dir(),
            state_path: PathBuf::from("/tmp/x.json"),
            commands: Default::default(),
        };
        assert!(save_pixmap(&core, vec![]).is_err());
        let bad = IconPixmap {
            width: 0,
            height: 4,
            data: vec![0; 64],
        };
        assert!(save_pixmap(&core, vec![bad]).is_err());
    }
}
