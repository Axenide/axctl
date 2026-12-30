use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::mpsc as tokio_mpsc;
use zbus::fdo::{Error as FdoError, RequestNameFlags, RequestNameReply};
use zbus::wire::OwnedVariant;
use zbus::{Connection, interface};

use crate::store;
use crate::{Core, Emit, Notification, OBJECT_PATH, SERVICE_NAME};

pub struct ServerHandle {
    shutdown: Option<tokio_mpsc::UnboundedSender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ServerHandle {
    pub fn shutdown(&mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct NotificationsIface {
    core: Arc<Core>,
}

#[interface(name = "org.freedesktop.Notifications")]
impl NotificationsIface {
    async fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedVariant>,
        expire_timeout: i32,
    ) -> Result<u32, FdoError> {
        let parsed_actions = parse_actions(&actions).map_err(FdoError::InvalidArgs)?;
        let mut input = Notification {
            app_name,
            app_icon,
            summary,
            body,
            actions: parsed_actions,
            urgency: 1,
            popup: true,
            ..Default::default()
        };
        let mut urgency = store::hint_uint8(hints.get("urgency")).unwrap_or(1);
        if urgency > 2 {
            urgency = 1;
        }
        input.urgency = urgency;
        input.category = store::hint_string(hints.get("category")).unwrap_or_default();
        input.desktop_entry = store::hint_string(hints.get("desktop-entry")).unwrap_or_default();
        input.resident = store::hint_bool(hints.get("resident")).unwrap_or(false);
        input.transient = store::hint_bool(hints.get("transient")).unwrap_or(false);

        let expire_timeout = normalize_expire_timeout(expire_timeout, urgency);
        input.timeout = expire_timeout;
        let core = self.core.clone();
        let result =
            tokio::task::spawn_blocking(move || -> Result<u32, crate::NotificationError> {
                let mut input = input;
                input.image = store::image_from_hints(&core, &hints)?;
                store::insert(&core, replaces_id, input, expire_timeout)
            })
            .await
            .map_err(|e| FdoError::Failed(e.to_string()))?;
        result.map_err(|e| FdoError::Failed(e.to_string()))
    }

    async fn close_notification(&self, id: u32) -> Result<(), FdoError> {
        let core = self.core.clone();
        let result = tokio::task::spawn_blocking(move || store::close_notification(&core, id, 3))
            .await
            .map_err(|e| FdoError::Failed(e.to_string()))?;
        result.map_err(|e| FdoError::Failed(e.to_string()))?;
        Ok(())
    }

    async fn get_capabilities(&self) -> Vec<String> {
        [
            "actions",
            "body",
            "body-markup",
            "icon-static",
            "persistence",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }

    async fn get_server_information(&self) -> (String, String, String, String) {
        (
            "axctl".to_string(),
            "Axenide".to_string(),
            "1".to_string(),
            "1.3".to_string(),
        )
    }

    async fn invoke_action(&self, id: u32, action_key: String) -> Result<(), FdoError> {
        let core = self.core.clone();
        tokio::task::spawn_blocking(move || store::invoke_action(&core, id, &action_key))
            .await
            .map_err(|e| FdoError::Failed(e.to_string()))?
            .map_err(|e| FdoError::Failed(e.to_string()))
    }

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> Result<(), zbus::Error>;

    #[zbus(signal)]
    async fn action_invoked(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        id: u32,
        action_key: String,
    ) -> Result<(), zbus::Error>;
}

pub(crate) fn parse_actions(actions: &[String]) -> Result<Vec<crate::Action>, String> {
    if actions.len() % 2 != 0 {
        return Err("actions must be identifier/text pairs".to_string());
    }
    Ok(actions
        .chunks(2)
        .map(|pair| crate::Action {
            id: pair[0].clone(),
            label: pair[1].clone(),
        })
        .collect())
}

pub(crate) fn normalize_expire_timeout(expire_timeout: i32, urgency: u8) -> i32 {
    if expire_timeout < -1 {
        return normalize_expire_timeout(-1, urgency);
    }
    if expire_timeout == -1 {
        if urgency == 2 {
            return 0;
        }
        return 5000;
    }
    expire_timeout
}

/// Starts the D-Bus server thread. Returns Err with the same semantics
/// as Go's Start (unavailable/conflict) after installing the status.
pub fn start_server(core: Arc<Core>) -> Result<ServerHandle, String> {
    let (ready_sender, ready_receiver) = std::sync::mpsc::channel::<Result<(), StartFailure>>();
    let (emit_tx, mut emit_rx) = tokio_mpsc::unbounded_channel::<Emit>();
    let (shutdown_tx, mut shutdown_rx) = tokio_mpsc::unbounded_channel::<()>();
    {
        let mut slot = core.emit_tx.lock().unwrap();
        *slot = Some(emit_tx);
    }
    let shutdown_requested = Arc::new(AtomicBool::new(false));
    let thread_shutdown_requested = shutdown_requested.clone();
    let thread_core = core.clone();
    let thread = std::thread::spawn(move || {
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(err) => {
                let _ = ready_sender.send(Err(StartFailure {
                    error: err.to_string(),
                    status: format!("unavailable: {err}"),
                }));
                return;
            }
        };
        runtime.block_on(async move {
            let fail = |err: String| StartFailure {
                status: format!("unavailable: {err}"),
                error: err,
            };
            if thread_shutdown_requested.load(Ordering::SeqCst) {
                return;
            }
            let iface = NotificationsIface {
                core: thread_core.clone(),
            };
            let conn_result = tokio::select! {
                biased;
                _ = shutdown_rx.recv() => return,
                result = zbus::connection::Builder::session()
                    .serve_at(OBJECT_PATH, iface)
                    .build() => result,
            };
            let conn = match conn_result {
                Ok(conn) => conn,
                Err(err) => {
                    let _ = ready_sender.send(Err(fail(err.to_string())));
                    return;
                }
            };
            if thread_shutdown_requested.load(Ordering::SeqCst) {
                return;
            }
            let reply_result = tokio::select! {
                biased;
                _ = shutdown_rx.recv() => return,
                result = conn.request_name_with_flags(
                    SERVICE_NAME,
                    RequestNameFlags::DO_NOT_QUEUE,
                ) => result,
            };
            if thread_shutdown_requested.load(Ordering::SeqCst) {
                return;
            }
            match reply_result {
                Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => {}
                Ok(_) => {
                    let error = format!("D-Bus name {SERVICE_NAME} is already owned");
                    let _ = ready_sender.send(Err(StartFailure {
                        status: format!("conflict: {error}"),
                        error,
                    }));
                    return;
                }
                Err(err) => {
                    let _ = ready_sender.send(Err(fail(err.to_string())));
                    return;
                }
            }
            if thread_shutdown_requested.load(Ordering::SeqCst) {
                return;
            }
            let _ = ready_sender.send(Ok(()));
            serve_loop(
                conn,
                &mut emit_rx,
                &mut shutdown_rx,
                &thread_shutdown_requested,
            )
            .await;
        });
    });

    // The thread above reports readiness; map failures to Go-style
    // status + error text.
    match ready_receiver.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(ServerHandle {
            shutdown: Some(shutdown_tx),
            thread: Some(thread),
        }),
        Ok(Err(failure)) => {
            core.state.lock().unwrap().status = failure.status;
            shutdown_requested.store(true, Ordering::SeqCst);
            let _ = shutdown_tx.send(());
            let _ = thread.join();
            Err(failure.error)
        }
        Err(_) => {
            shutdown_requested.store(true, Ordering::SeqCst);
            let _ = shutdown_tx.send(());
            let _ = thread.join();
            Err("starting notification service timed out".to_string())
        }
    }
}

struct StartFailure {
    error: String,
    status: String,
}

async fn serve_loop(
    conn: Connection,
    emit_rx: &mut tokio_mpsc::UnboundedReceiver<Emit>,
    shutdown_rx: &mut tokio_mpsc::UnboundedReceiver<()>,
    shutdown_requested: &AtomicBool,
) {
    loop {
        if shutdown_requested.load(Ordering::SeqCst) {
            break;
        }
        tokio::select! {
            _ = shutdown_rx.recv() => break,
            emit = emit_rx.recv() => {
                let Some(emit) = emit else { break };
                let message = match emit {
                    Emit::NotificationClosed { id, reason } => {
                        zbus::Message::signal(
                            OBJECT_PATH,
                            "org.freedesktop.Notifications",
                            "NotificationClosed",
                        )
                        .build(&(id, reason))
                    }
                    Emit::ActionInvoked { id, action } => {
                        zbus::Message::signal(
                            OBJECT_PATH,
                            "org.freedesktop.Notifications",
                            "ActionInvoked",
                        )
                        .build(&(id, action.as_str()))
                    }
                };
                match message {
                    Ok(message) => {
                        if let Err(err) = conn.send(&message).await {
                            eprintln!("[notifications] emit close signal: {err}");
                        }
                    }
                    Err(err) => {
                        eprintln!("[notifications] emit close signal: {err}");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{normalize_expire_timeout, parse_actions};

    #[test]
    fn expire_timeout_defaults() {
        assert_eq!(normalize_expire_timeout(-1, 1), 5000);
        assert_eq!(normalize_expire_timeout(-1, 0), 5000);
        assert_eq!(normalize_expire_timeout(-1, 2), 0);
        assert_eq!(normalize_expire_timeout(-99, 1), 5000);
    }

    #[test]
    fn expire_timeout_explicit_values_pass_through() {
        assert_eq!(normalize_expire_timeout(0, 1), 0);
        assert_eq!(normalize_expire_timeout(1234, 1), 1234);
    }

    #[test]
    fn parse_actions_pairs_odd_and_empty() {
        assert!(parse_actions(&[]).unwrap().is_empty());
        let actions = parse_actions(&[
            "act1".to_string(),
            "Act".to_string(),
            "default".to_string(),
            "Open".to_string(),
        ])
        .unwrap();
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].id, "act1");
        assert_eq!(actions[0].label, "Act");
        assert_eq!(actions[1].id, "default");
        assert_eq!(
            parse_actions(&["act1".to_string()]).unwrap_err(),
            "actions must be identifier/text pairs"
        );
        assert_eq!(
            parse_actions(&["act1".to_string(), "Act".to_string(), "default".to_string()])
                .unwrap_err(),
            "actions must be identifier/text pairs"
        );
    }
}
