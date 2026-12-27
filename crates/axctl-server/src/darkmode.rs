use std::sync::Arc;

use axctl_darkmode::{CommandRunner, Service};
use axctl_protocol::raw_value;
use serde::Serialize;
use serde_json::value::RawValue;

use crate::server::{CategoryHandler, HandlerCtx};

#[derive(Serialize)]
struct DarkStatus {
    dark: bool,
}

/// Handler for the `Darkmode.*` category.
pub struct DarkmodeHandler<R: CommandRunner = axctl_darkmode::SystemRunner> {
    service: Arc<Service<R>>,
}

impl DarkmodeHandler {
    pub fn new() -> Self {
        Self {
            service: Arc::new(Service::new()),
        }
    }
}

impl<R: CommandRunner> DarkmodeHandler<R> {
    pub fn with_service(service: Arc<Service<R>>) -> Self {
        Self { service }
    }
}

impl Default for DarkmodeHandler {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: CommandRunner> CategoryHandler for DarkmodeHandler<R> {
    fn handle(
        &self,
        _ctx: &HandlerCtx,
        action: &str,
        _params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        match action {
            "On" => {
                self.service.set_dark_mode(true)?;
                Ok(None)
            }
            "Off" => {
                self.service.set_dark_mode(false)?;
                Ok(None)
            }
            "Toggle" => {
                let dark = self.service.is_dark_mode()?;
                self.service.set_dark_mode(!dark)?;
                Ok(None)
            }
            "Status" => {
                let dark = self.service.is_dark_mode()?;
                Ok(Some(raw_value(&DarkStatus { dark })))
            }
            _ => Err("method not found".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeRunner {
        dark: Mutex<bool>,
    }

    impl CommandRunner for FakeRunner {
        fn output(&self, _name: &str, _args: &[&str]) -> Result<String, String> {
            Ok(if *self.dark.lock().unwrap() {
                "'prefer-dark'\n".into()
            } else {
                "'prefer-light'\n".into()
            })
        }
        fn run(&self, _name: &str, args: &[&str]) -> Result<(), String> {
            *self.dark.lock().unwrap() = args.contains(&"prefer-dark");
            Ok(())
        }
    }

    #[test]
    fn handler_actions() {
        let service = Arc::new(Service::with_runner(FakeRunner {
            dark: Mutex::new(false),
        }));
        let handler = DarkmodeHandler::with_service(service);
        let cache = Arc::new(axctl_ipc::StateCache::new());
        let ctx = HandlerCtx {
            bundle: axctl_ipc::Bundle::default(),
            cache: cache.clone(),
            hub: crate::hub::EventHub::new(cache, Arc::new(std::sync::RwLock::new(None))),
            overview_open: Arc::new(std::sync::RwLock::new(None)),
            keymon_status: None,
            cfg_state: Arc::new(axctl_config::ConfigState::new()),
            apply_mu: Arc::new(std::sync::Mutex::new(())),
            app_revision: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        };
        let status = handler.handle(&ctx, "Status", None).unwrap().unwrap();
        assert_eq!(status.get(), r#"{"dark":false}"#);
        handler.handle(&ctx, "On", None).unwrap();
        let status = handler.handle(&ctx, "Status", None).unwrap().unwrap();
        assert_eq!(status.get(), r#"{"dark":true}"#);
        handler.handle(&ctx, "Toggle", None).unwrap();
        let status = handler.handle(&ctx, "Status", None).unwrap().unwrap();
        assert_eq!(status.get(), r#"{"dark":false}"#);
        assert_eq!(
            handler.handle(&ctx, "Bogus", None).unwrap_err(),
            "method not found"
        );
    }
}
