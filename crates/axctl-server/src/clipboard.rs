use std::collections::HashMap;
use std::sync::Arc;

use axctl_protocol::raw_value;
use base64::Engine;
use serde::Deserialize;
use serde_json::{Map, Value, value::RawValue};

use crate::server::{CategoryHandler, HandlerCtx};

const CLIPBOARD_SIZE_LIMIT: usize = 16 << 20;

#[derive(Default, Deserialize)]
struct ClipboardParams {
    #[serde(default)]
    id: String,
    #[serde(default, rename = "mimeType")]
    mime_type: String,
    #[serde(default)]
    data: Option<String>,
    #[serde(default)]
    position: Option<i64>,
}

/// Handler for the `Clipboard.*` category, mirroring Go
/// `handleClipboard` validations and result shapes.
pub struct ClipboardHandler {
    bindings: Arc<axctl_clipboard::ClipboardBindings>,
}

impl ClipboardHandler {
    pub fn new(bindings: Arc<axctl_clipboard::ClipboardBindings>) -> Self {
        Self { bindings }
    }
}

fn decode(params: Option<&RawValue>) -> Result<ClipboardParams, String> {
    match params {
        None => Ok(ClipboardParams::default()),
        Some(raw) => {
            serde_json::from_str(raw.get()).map_err(|_| "invalid clipboard params".to_string())
        }
    }
}

impl CategoryHandler for ClipboardHandler {
    fn handle(
        &self,
        _ctx: &HandlerCtx,
        action: &str,
        params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        let p = decode(params)?;

        match action {
            "Restore" | "HistoryDelete" | "HistoryMove" => {
                if p.id.is_empty() {
                    return Err("clipboard history ID is required".to_string());
                }
            }
            "Paste" => {}
            _ => {
                if !p.id.is_empty() {
                    return Err("unexpected clipboard history ID".to_string());
                }
            }
        }
        if action == "HistoryMove" {
            if p.position.is_none_or(|pos| pos < 1) {
                return Err("clipboard history position must be a positive integer".to_string());
            }
        } else if p.position.is_some() {
            return Err("clipboard position is only supported by HistoryMove".to_string());
        }
        if !p.mime_type.is_empty() && action != "Copy" && action != "Paste" {
            return Err("clipboard mimeType is only supported by Copy and Paste".to_string());
        }
        if p.mime_type.len() > 255 || p.mime_type.contains('\0') {
            return Err("invalid clipboard MIME type".to_string());
        }
        if p.data.is_some() && action != "Copy" {
            return Err("clipboard data is only supported by Copy".to_string());
        }

        if action == "Status" {
            return Ok(Some(raw_value(&self.status())));
        }

        let Some(service) = self.bindings.service() else {
            return Err(self
                .bindings
                .error()
                .unwrap_or_else(|| "clipboard manager is disabled".to_string()));
        };

        let wants_history = action.starts_with("History") || !p.id.is_empty();
        if wants_history {
            if !service.has_history() {
                return Err(service
                    .history_err()
                    .unwrap_or_else(|| "clipboard history is disabled".to_string()));
            }
            match action {
                "History" => return Ok(Some(raw_value(&service.history_list()?))),
                "HistoryClear" => {
                    service.clear_history()?;
                    return Ok(Some(raw_value(&true)));
                }
                "HistoryDelete" => {
                    service.history_delete(&p.id)?;
                    return Ok(Some(raw_value(&true)));
                }
                "HistoryMove" => {
                    service.history_move(&p.id, p.position.unwrap_or(0))?;
                    return Ok(Some(raw_value(&true)));
                }
                _ => {}
            }
        }

        if p.id.is_empty() || action == "Restore" {
            if let Some(err) = service.selection_err() {
                return Err(err);
            }
        }

        match action {
            "Types" => Ok(Some(raw_value(&service.selection_types()))),
            "Clear" => {
                selection_copy(&service, &HashMap::new())?;
                Ok(Some(raw_value(&true)))
            }
            "Copy" => {
                let (Some(data_b64), mime) = (&p.data, &p.mime_type) else {
                    return Err("clipboard copy requires mimeType and base64 data".to_string());
                };
                if mime.is_empty() {
                    return Err("clipboard copy requires mimeType and base64 data".to_string());
                }
                if data_b64.len() > encoded_len(CLIPBOARD_SIZE_LIMIT) {
                    return Err("clipboard data exceeds 16 MiB".to_string());
                }
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data_b64)
                    .map_err(|_| "invalid base64 clipboard data".to_string())?;
                if bytes.len() > CLIPBOARD_SIZE_LIMIT {
                    return Err("clipboard data exceeds 16 MiB".to_string());
                }
                let mut formats = HashMap::new();
                formats.insert(mime.clone(), bytes);
                selection_copy(&service, &formats)?;
                service.record(&formats);
                Ok(Some(raw_value(&true)))
            }
            "Restore" => {
                let formats = service.history_read(&p.id)?;
                selection_copy(&service, &formats)?;
                Ok(Some(raw_value(&true)))
            }
            "Paste" => {
                let formats = if !p.id.is_empty() {
                    service.history_read(&p.id)?
                } else {
                    service.with_selection(|m| m.snapshot()).unwrap_or_default()
                };
                select_format(&formats, &p.mime_type).map(|v| Some(raw_value(&v)))
            }
            _ => Err("unknown clipboard action".to_string()),
        }
    }
}

impl ClipboardHandler {
    fn status(&self) -> Value {
        let mut status = Map::new();
        status.insert("available".into(), Value::Bool(false));
        status.insert("mimeTypes".into(), Value::Array(Vec::new()));
        status.insert("history".into(), Value::String("disabled".to_string()));

        let Some(service) = self.bindings.service() else {
            if let Some(err) = self.bindings.error() {
                status.insert("error".into(), Value::String(err));
            }
            return Value::Object(status);
        };

        match service.selection_err() {
            Some(err) => {
                status.insert("error".into(), Value::String(err));
            }
            None => {
                status.insert("available".into(), Value::Bool(true));
                status.insert(
                    "mimeTypes".into(),
                    Value::Array(
                        service
                            .selection_types()
                            .into_iter()
                            .map(Value::String)
                            .collect(),
                    ),
                );
            }
        }
        if let Some(history_err) = service.history_err() {
            status.insert("history".into(), Value::String("unavailable".to_string()));
            status.insert("historyError".into(), Value::String(history_err));
        }
        if service.has_history() {
            status.insert("history".into(), Value::String("ready".to_string()));
            if let Err(err) = service.history_list() {
                let state = if err.contains("desktop keyring locked") {
                    "locked"
                } else {
                    "unavailable"
                };
                status.insert("history".into(), Value::String(state.to_string()));
                status.insert("historyError".into(), Value::String(err));
            }
            status.insert("historyDropped".into(), Value::from(service.dropped()));
        }
        Value::Object(status)
    }
}

fn encoded_len(n: usize) -> usize {
    n.div_ceil(3) * 4
}

fn selection_copy(
    service: &axctl_clipboard::ClipboardService,
    formats: &HashMap<String, Vec<u8>>,
) -> Result<(), String> {
    match service.with_selection(|m| m.copy(formats)) {
        Some(result) => result,
        None => Err("clipboard manager is disabled".to_string()),
    }
}

fn select_format(formats: &HashMap<String, Vec<u8>>, mime_type: &str) -> Result<Value, String> {
    if formats.is_empty() {
        return Err("clipboard has no available selection".to_string());
    }
    let mut mime_type = mime_type.to_string();
    if mime_type.is_empty() {
        let mut types: Vec<&String> = formats.keys().collect();
        types.sort();
        mime_type = types[0].clone();
        for preferred in ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"] {
            if formats.contains_key(preferred) {
                mime_type = preferred.to_string();
                break;
            }
        }
    }
    let Some(data) = formats.get(&mime_type) else {
        return Err("requested clipboard MIME type is unavailable".to_string());
    };
    let mut map = Map::new();
    map.insert(
        "data".into(),
        Value::String(base64::engine::general_purpose::STANDARD.encode(data)),
    );
    map.insert("mimeType".into(), Value::String(mime_type));
    Ok(Value::Object(map))
}
