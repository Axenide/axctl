use std::collections::HashMap;

use axctl_protocol::raw_value;
use serde_json::value::RawValue;

use crate::server::KeymonStatusProbe;

impl KeymonStatusProbe for axctl_keymon::Monitor {
    fn status_json(&self) -> Box<RawValue> {
        raw_value(&self.status())
    }

    fn set_binds(&self, binds: &HashMap<String, String>) {
        self.set_binds(binds)
    }
}
