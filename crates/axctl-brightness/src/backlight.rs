use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use super::{Backend, Device, KIND_BACKLIGHT, clamp01};
use crate::fallback::{ToolRunner, fallback_apply_backlight, fallback_read_backlight};

pub struct BacklightBackend {
    root: PathBuf,
    runner: Arc<dyn ToolRunner>,
}

impl BacklightBackend {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_runner(root, Arc::new(crate::fallback::SystemToolRunner))
    }

    pub fn with_runner(root: impl Into<PathBuf>, runner: Arc<dyn ToolRunner>) -> Self {
        Self {
            root: root.into(),
            runner,
        }
    }

    fn kernel_name(device: &Device) -> &str {
        device
            .name
            .strip_prefix("backlight-")
            .unwrap_or(&device.name)
    }

    fn read_attr(&self, device: &Device, attr: &str) -> Result<i64, String> {
        let path = self.root.join(Self::kernel_name(device)).join(attr);
        let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        raw.trim()
            .parse::<i64>()
            .map_err(|_| format!("invalid integer in {path:?}"))
    }
}

impl Backend for BacklightBackend {
    fn kind(&self) -> &'static str {
        KIND_BACKLIGHT
    }

    fn enumerate(&self) -> Result<Vec<Device>, String> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err.to_string()),
        };
        let mut names: Vec<String> = Vec::new();
        for entry in entries.flatten() {
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if !is_dir {
                continue;
            }
            let dir = entry.path();
            if !dir.join("brightness").exists() || !dir.join("max_brightness").exists() {
                continue;
            }
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
        names.sort();
        Ok(names
            .into_iter()
            .map(|name| Device {
                name: format!("backlight-{name}"),
                key: "backlight".to_string(),
                kind: KIND_BACKLIGHT.to_string(),
                ..Default::default()
            })
            .collect())
    }

    fn read(&self, device: &Device) -> Result<f64, String> {
        let kernel = Self::kernel_name(device);
        let max = match self.read_attr(device, "max_brightness") {
            Ok(max) => max,
            Err(err) => {
                if let Ok(value) = fallback_read_backlight(&*self.runner, kernel) {
                    return Ok(value);
                }
                return Err(err);
            }
        };
        let current = match self.read_attr(device, "brightness") {
            Ok(cur) => cur,
            Err(err) => {
                if let Ok(value) = fallback_read_backlight(&*self.runner, kernel) {
                    return Ok(value);
                }
                return Err(err);
            }
        };
        if max <= 0 {
            return Err(format!(
                "backlight {:?} reports invalid max_brightness {}",
                device.name, max
            ));
        }
        Ok(clamp01(current as f64 / max as f64))
    }

    fn apply(&self, device: &Device, value: f64) -> Result<(), String> {
        let kernel = Self::kernel_name(device).to_string();
        match self.read_attr(device, "max_brightness") {
            Ok(max) if max > 0 => {
                let mut raw = (value * max as f64 + 0.5) as i64;
                // Historical floor: 0% maps to the smallest nonzero step
                // (1% of range, at least one raw unit) instead of off.
                let min_raw = ((max + 99) / 100).max(1);
                if raw < min_raw {
                    raw = min_raw;
                }
                if raw > max {
                    raw = max;
                }
                let path = self.root.join(Self::kernel_name(device)).join("brightness");
                match fs::write(&path, format!("{raw}\n")) {
                    Ok(()) => Ok(()),
                    Err(err) => {
                        if fallback_apply_backlight(&*self.runner, &kernel, value).is_ok() {
                            return Ok(());
                        }
                        if err.kind() == io::ErrorKind::PermissionDenied {
                            return Err(format!(
                                "writing {}: {err} (the daemon user needs the video group for /sys/class/backlight)",
                                path.display()
                            ));
                        }
                        Err(err.to_string())
                    }
                }
            }
            Ok(max) => {
                if fallback_apply_backlight(&*self.runner, &kernel, value).is_ok() {
                    return Ok(());
                }
                Err(format!(
                    "backlight {:?} reports invalid max_brightness {}",
                    device.name, max
                ))
            }
            Err(err) => {
                if fallback_apply_backlight(&*self.runner, &kernel, value).is_ok() {
                    return Ok(());
                }
                Err(err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct NoTools;
    impl ToolRunner for NoTools {
        fn output(&self, _n: &str, _a: &[&str]) -> Result<String, String> {
            Err("not available".into())
        }
        fn run(&self, _n: &str, _a: &[&str]) -> Result<(), String> {
            Err("not available".into())
        }
        fn available(&self, _n: &str) -> bool {
            false
        }
    }

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn fake_sysfs(max: i64, current: i64) -> std::path::PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("axctl-backlight-test-{}-{n}", std::process::id()));
        let panel = root.join("amdgpu_bl1");
        std::fs::create_dir_all(&panel).unwrap();
        std::fs::write(panel.join("max_brightness"), format!("{max}\n")).unwrap();
        std::fs::write(panel.join("brightness"), format!("{current}\n")).unwrap();
        root
    }

    fn device() -> Device {
        Device {
            name: "backlight-amdgpu_bl1".into(),
            kind: KIND_BACKLIGHT.into(),
            ..Default::default()
        }
    }

    #[test]
    fn enumerate_read_apply_with_floor() {
        let root = fake_sysfs(255, 128);
        let backend = BacklightBackend::with_runner(&root, Arc::new(NoTools));
        let devices = backend.enumerate().unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "backlight-amdgpu_bl1");
        assert_eq!(devices[0].key, "backlight");
        let value = backend.read(&device()).unwrap();
        assert!((value - 128.0 / 255.0).abs() < 1e-9);
        backend.apply(&device(), 0.0).unwrap();
        let written: i64 = std::fs::read_to_string(root.join("amdgpu_bl1/brightness"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // minRaw = ceil(255/100) = 3
        assert_eq!(written, 3);
        backend.apply(&device(), 1.0).unwrap();
        let written: i64 = std::fs::read_to_string(root.join("amdgpu_bl1/brightness"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(written, 255);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_root_enumerates_empty() {
        let backend =
            BacklightBackend::with_runner("/nonexistent-axctl-backlight", Arc::new(NoTools));
        assert!(backend.enumerate().unwrap().is_empty());
    }
}
