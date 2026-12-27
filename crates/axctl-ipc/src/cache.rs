use std::sync::RwLock;

use crate::types::{Monitor, Window, Workspace};

/// Memory-backed compositor state. The cache owns its slices: setters copy
/// in, getters copy out, so callers can never observe or cause races with
/// concurrent updates.
#[derive(Default)]
pub struct StateCache {
    windows: RwLock<Vec<Window>>,
    workspaces: RwLock<Vec<Workspace>>,
    monitors: RwLock<Vec<Monitor>>,
}

impl StateCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_window(&self, window: Window) {
        self.windows.write().unwrap().push(window);
    }

    pub fn remove_window(&self, id: &str) {
        self.windows.write().unwrap().retain(|w| w.id != id);
    }

    pub fn update_window_title(&self, id: &str, title: &str) {
        for w in self.windows.write().unwrap().iter_mut() {
            if w.id == id {
                w.title = title.to_string();
                break;
            }
        }
    }

    pub fn update_window_workspace(&self, id: &str, workspace_id: &str, monitor_id: &str) {
        for w in self.windows.write().unwrap().iter_mut() {
            if w.id == id {
                w.workspace_id = workspace_id.to_string();
                if !monitor_id.is_empty() {
                    w.monitor_id = monitor_id.to_string();
                }
                break;
            }
        }
    }

    pub fn update_window_state(&self, id: &str, is_fullscreen: bool) {
        for w in self.windows.write().unwrap().iter_mut() {
            if w.id == id {
                w.is_fullscreen = is_fullscreen;
                break;
            }
        }
    }

    pub fn set_windows(&self, windows: Vec<Window>) {
        *self.windows.write().unwrap() = windows;
    }

    pub fn get_windows(&self) -> Vec<Window> {
        self.windows.read().unwrap().clone()
    }

    pub fn set_workspaces(&self, workspaces: Vec<Workspace>) {
        *self.workspaces.write().unwrap() = workspaces;
    }

    pub fn get_workspaces(&self) -> Vec<Workspace> {
        self.workspaces.read().unwrap().clone()
    }

    pub fn set_monitors(&self, monitors: Vec<Monitor>) {
        *self.monitors.write().unwrap() = monitors;
    }

    pub fn get_monitors(&self) -> Vec<Monitor> {
        self.monitors.read().unwrap().clone()
    }

    pub fn mark_window_focused(&self, id: &str) {
        for w in self.windows.write().unwrap().iter_mut() {
            w.is_focused = w.id == id;
        }
    }

    pub fn update_window_floating(&self, id: &str, floating: bool) {
        for w in self.windows.write().unwrap().iter_mut() {
            if w.id == id {
                w.is_floating = floating;
                break;
            }
        }
    }

    pub fn update_window_geometry(
        &self,
        id: &str,
        x: i64,
        y: i64,
        width: i64,
        height: i64,
    ) -> bool {
        for w in self.windows.write().unwrap().iter_mut() {
            if w.id == id {
                w.x = x;
                w.y = y;
                w.width = width;
                w.height = height;
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: &str) -> Window {
        Window {
            id: id.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn cache_returns_copies() {
        let cache = StateCache::new();
        cache.set_windows(vec![Window {
            id: "1".to_string(),
            title: "one".to_string(),
            ..Default::default()
        }]);
        let mut got = cache.get_windows();
        got[0].title = "mutated".to_string();
        got.push(window("2"));
        let fresh = cache.get_windows();
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].title, "one");

        let mut input = vec![window("9")];
        cache.set_windows(input.clone());
        input[0].id = "changed".to_string();
        assert_eq!(cache.get_windows()[0].id, "9");
    }

    #[test]
    fn update_window_geometry_matches_go() {
        let cache = StateCache::new();
        cache.set_windows(vec![
            Window {
                id: "1".to_string(),
                x: 1,
                y: 2,
                width: 3,
                height: 4,
                ..Default::default()
            },
            Window {
                id: "2".to_string(),
                x: 5,
                y: 6,
                width: 7,
                height: 8,
                ..Default::default()
            },
        ]);
        assert!(cache.update_window_geometry("1", 10, 20, 300, 400));
        let got = cache.get_windows();
        assert_eq!(got.len(), 2);
        assert_eq!(
            (got[0].x, got[0].y, got[0].width, got[0].height),
            (10, 20, 300, 400)
        );
        assert_eq!(
            (got[1].x, got[1].y, got[1].width, got[1].height),
            (5, 6, 7, 8)
        );

        let before = cache.get_windows();
        assert!(!cache.update_window_geometry("unknown", 0, 0, 0, 0));
        assert_eq!(cache.get_windows(), before);
    }
}
