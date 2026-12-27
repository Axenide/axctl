//! MPRIS media player client over the session D-Bus (zbus).
//!
//! The client owns a dedicated thread running a current-thread tokio
//! runtime; synchronous callers in the daemon send commands over a
//! channel and wait for replies with the caller's timeout, mirroring
//! the Go context-cancellation behavior.

pub mod convert;
pub mod watch;
pub mod worker;

pub use watch::{Event, WatchHandle};
pub use worker::{MprisError, PlayerInfo};

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::value::RawValue;
use tokio::sync::mpsc as tokio_mpsc;

enum Command {
    List {
        reply: mpsc::Sender<Result<Vec<String>, MprisError>>,
    },
    Execute {
        player: String,
        action: String,
        value: Option<String>,
        key: String,
        reply: mpsc::Sender<Result<Option<Box<RawValue>>, MprisError>>,
    },
    Shutdown,
}

pub struct Client {
    commands: Option<tokio_mpsc::UnboundedSender<Command>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Client {
    /// Connects to the session bus (eager handshake, like Go).
    pub fn connect() -> Result<Self, String> {
        let (ready_sender, ready_receiver) = mpsc::channel::<Result<(), String>>();
        let (command_sender, mut command_receiver) = tokio_mpsc::unbounded_channel::<Command>();
        let thread = thread::spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(err) => {
                    let _ = ready_sender.send(Err(err.to_string()));
                    return;
                }
            };
            runtime.block_on(async move {
                let conn = match zbus::Connection::session().await {
                    Ok(conn) => conn,
                    Err(err) => {
                        let _ = ready_sender.send(Err(err.to_string()));
                        return;
                    }
                };
                let _ = ready_sender.send(Ok(()));
                while let Some(command) = command_receiver.recv().await {
                    match command {
                        Command::List { reply } => {
                            let result = worker::list_players(&conn).await;
                            let _ = reply.send(result);
                        }
                        Command::Execute {
                            player,
                            action,
                            value,
                            key,
                            reply,
                        } => {
                            let result =
                                execute_on(&conn, &player, &action, value.as_deref(), &key).await;
                            let _ = reply.send(result);
                        }
                        Command::Shutdown => break,
                    }
                }
            });
        });
        ready_receiver
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "connecting to session bus timed out".to_string())??;
        Ok(Self {
            commands: Some(command_sender),
            thread: Some(thread),
        })
    }

    pub fn list(&self, timeout: Duration) -> Result<Vec<String>, MprisError> {
        let (reply_sender, reply_receiver) = mpsc::channel();
        self.send(Command::List {
            reply: reply_sender,
        })?;
        reply_receiver
            .recv_timeout(timeout)
            .map_err(|_| MprisError::Other("context deadline exceeded".to_string()))?
    }

    pub fn execute(
        &self,
        player: &str,
        action: &str,
        value: Option<&str>,
        key: &str,
        timeout: Duration,
    ) -> Result<Option<Box<RawValue>>, MprisError> {
        let (reply_sender, reply_receiver) = mpsc::channel();
        self.send(Command::Execute {
            player: player.to_string(),
            action: action.to_string(),
            value: value.map(str::to_string),
            key: key.to_string(),
            reply: reply_sender,
        })?;
        reply_receiver
            .recv_timeout(timeout)
            .map_err(|_| MprisError::Other("context deadline exceeded".to_string()))?
    }

    fn send(&self, command: Command) -> Result<(), MprisError> {
        let sender = self
            .commands
            .as_ref()
            .ok_or_else(|| MprisError::Other("MPRIS client closed".to_string()))?;
        sender
            .send(command)
            .map_err(|_| MprisError::Other("MPRIS client closed".to_string()))
    }

    pub fn close(&mut self) -> Result<(), String> {
        if let Some(sender) = self.commands.take() {
            let _ = sender.send(Command::Shutdown);
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        Ok(())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

async fn execute_on(
    conn: &zbus::Connection,
    player: &str,
    action: &str,
    value: Option<&str>,
    key: &str,
) -> Result<Option<Box<RawValue>>, MprisError> {
    if player.is_empty() {
        return Err(MprisError::Other(
            "MPRIS player name is required".to_string(),
        ));
    }
    let well_known = format!("{}{player}", worker::PLAYER_PREFIX);
    let owner = worker::get_name_owner(conn, &well_known).await?;
    let endpoint = worker::Endpoint::new(conn, &owner).await?;
    if action == "Info" {
        return endpoint.info(player).await;
    }
    endpoint.execute(action, value, key).await
}
