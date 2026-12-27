use axctl_ipc::{ConfigManager, IpcError, Layout, LayoutManager, LayoutSource, Layouts, Result};
use serde_json::Value;

use super::Niri;

impl ConfigManager for Niri {
    fn get_config(&self, _key: &str) -> Result<Value> {
        Err(IpcError::NotSupported)
    }

    fn set_config(&self, _key: &str, _value: &Value) -> Result<()> {
        Err(IpcError::NotSupported)
    }

    fn batch_config(&self, configs: &Value) -> Result<()> {
        let Some(map) = configs.as_object() else {
            return Ok(());
        };
        for (key, value) in map {
            self.set_config(key, value)?;
        }
        Ok(())
    }

    fn batch_keybinds(&self, _json_payload: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }

    fn raw_batch(&self, _command: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }

    fn reload_config(&self) -> Result<()> {
        self.load_config("")
    }

    fn get_animations(&self) -> Result<Value> {
        Err(IpcError::NotSupported)
    }

    fn bind_key(&self, _mods: &str, _key: &str, _command: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }

    fn unbind_key(&self, _mods: &str, _key: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }
}

impl Niri {
    pub fn load_config(&self, path: &str) -> Result<()> {
        let mut args = serde_json::Map::new();
        if !path.is_empty() {
            args.insert("path".into(), Value::String(path.to_string()));
        }
        self.request_action(serde_json::json!({"LoadConfigFile": Value::Object(args)}))
    }
}

impl LayoutManager for Niri {
    fn set_layout(&self, _name: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }

    fn list_layouts(&self) -> Result<Layouts> {
        Ok(Layouts {
            items: Some(vec![Layout {
                name: "scrolling".to_string(),
                current: true,
                source: Some(LayoutSource::Static),
            }]),
            active: String::new(),
            compositor: "niri".to_string(),
            source: LayoutSource::Static,
        })
    }
}
