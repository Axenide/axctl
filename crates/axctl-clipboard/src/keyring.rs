//! Desktop keyring (Secret Service) key provider ported from Go
//! `pkg/clipboard/keyring.go`. The key is stored as a plain session
//! secret item; prompts are never triggered (locked keyring errors).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use zbus::proxy::MethodFlags;
use zbus::wire::{OwnedObjectPath, OwnedVariant};
use zbus::{Connection, Proxy};

const SECRET_SERVICE: &str = "org.freedesktop.secrets";
const SECRET_ROOT: &str = "/org/freedesktop/secrets";
const SECRET_API: &str = "org.freedesktop.Secret.";
const SECRET_SIZE: usize = 32;
const SECRET_MIME: &str = "application/octet-stream";

#[derive(Debug)]
pub enum KeyError {
    NotFound,
    Locked,
    Unavailable,
    Invalid,
    Other(String),
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyError::NotFound => write!(f, "clipboard secret key not found"),
            KeyError::Locked => write!(f, "desktop keyring locked"),
            KeyError::Unavailable => write!(f, "desktop keyring unavailable"),
            KeyError::Invalid => write!(f, "invalid or ambiguous clipboard secret key"),
            KeyError::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for KeyError {}

fn secret_key_attributes() -> HashMap<String, String> {
    let mut attrs = HashMap::new();
    attrs.insert("application".to_string(), "axctl".to_string());
    attrs.insert(
        "purpose".to_string(),
        "clipboard-history-key-v1".to_string(),
    );
    attrs
}

static ACCESS: Mutex<()> = Mutex::new(());
static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

/// Reads (or optionally creates) the clipboard history key without
/// prompting or unlocking. Access is serialized process-wide, like Go.
pub fn secret_key(allow_create: bool) -> Result<Vec<u8>, KeyError> {
    let _guard = ACCESS.lock().unwrap_or_else(|e| e.into_inner());

    let address = resolve_address()?;
    let _ = address;

    let runtime = RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build tokio runtime")
    });
    let result = runtime.block_on(async move {
        match tokio::time::timeout(Duration::from_secs(5), secret_key_async(allow_create)).await {
            Ok(result) => result,
            Err(_) => Err(KeyError::Other("context deadline exceeded".to_string())),
        }
    });
    result
}

fn resolve_address() -> Result<String, KeyError> {
    let mut address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    if address.is_empty() {
        if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
            if runtime_dir.starts_with('/') && !runtime_dir.contains([',', ';']) {
                address = format!("unix:path={}/bus", runtime_dir.trim_end_matches('/'));
            }
        }
    }
    for candidate in address.split(';') {
        if !candidate.starts_with("unix:") {
            return Err(KeyError::Unavailable);
        }
    }
    Ok(address)
}

async fn secret_key_async(allow_create: bool) -> Result<Vec<u8>, KeyError> {
    let conn = Connection::session().await.map_err(|e| safe_error(&e))?;

    let bus = bus_proxy(&conn).await?;
    let owner: String = call(&bus, "GetNameOwner", &(SECRET_SERVICE,))
        .await
        .map_err(|e| safe_error(&e))?;
    if !owner.starts_with(':') {
        return Err(KeyError::Unavailable);
    }
    let uid: u32 = call(&bus, "GetConnectionUnixUser", &(owner.as_str(),))
        .await
        .map_err(|e| safe_error(&e))?;
    if uid != unsafe { libc::getuid() } {
        return Err(KeyError::Unavailable);
    }

    let ring = Ring {
        conn: &conn,
        owner: owner.clone(),
    };
    let mut item = match ring.find().await {
        Ok(item) => item,
        Err(KeyError::NotFound) if allow_create => String::new(),
        Err(e) => return Err(e),
    };

    let (output, session): (OwnedVariant, OwnedObjectPath) = call(
        &ring
            .proxy(SECRET_ROOT, "org.freedesktop.Secret.Service")
            .await?,
        "OpenSession",
        &("plain", OwnedVariant::from(zbus::Str::from_static(""))),
    )
    .await
    .map_err(|e| safe_error(&e))?;
    let session = session.to_string();
    if !valid_secret_path(&session) {
        return Err(KeyError::Unavailable);
    }
    if !matches!(&*output, zbus::wire::Variant::Str(s) if s.as_str().is_empty()) {
        return Err(KeyError::Unavailable);
    }

    let result = async {
        if item.is_empty() {
            item = ring.create(&session).await?;
        }
        let session_path =
            OwnedObjectPath::try_from(session.clone()).map_err(|_| KeyError::Unavailable)?;
        let secret: (OwnedObjectPath, Vec<u8>, Vec<u8>, String) = call(
            &ring.proxy(&item, "org.freedesktop.Secret.Item").await?,
            "GetSecret",
            &(session_path,),
        )
        .await
        .map_err(|e| safe_error(&e))?;
        if secret.0.as_str() != session
            || !secret.1.is_empty()
            || secret.2.len() != SECRET_SIZE
            || secret.3 != SECRET_MIME
        {
            return Err(KeyError::Invalid);
        }
        Ok(secret.2)
    }
    .await;

    let _: Result<(), zbus::Error> = call(
        &ring
            .proxy(&session, "org.freedesktop.Secret.Session")
            .await?,
        "Close",
        &(),
    )
    .await;

    result
}

struct Ring<'a> {
    conn: &'a Connection,
    owner: String,
}

impl Ring<'_> {
    async fn proxy(&self, path: &str, interface: &'static str) -> Result<Proxy<'static>, KeyError> {
        Proxy::new(self.conn, self.owner.clone(), path.to_string(), interface)
            .await
            .map_err(|e| safe_error(&e))
    }
}

impl Ring<'_> {
    async fn find(&self) -> Result<String, KeyError> {
        let (unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = call(
            &self
                .proxy(SECRET_ROOT, "org.freedesktop.Secret.Service")
                .await?,
            "SearchItems",
            &(secret_key_attributes(),),
        )
        .await
        .map_err(|e| safe_error(&e))?;
        for path in unlocked.iter().chain(locked.iter()) {
            if !valid_secret_path(path.as_str()) {
                return Err(KeyError::Invalid);
            }
        }
        if unlocked.len() + locked.len() > 1 {
            return Err(KeyError::Invalid);
        }
        if !locked.is_empty() {
            return Err(KeyError::Locked);
        }
        match unlocked.first() {
            Some(path) => Ok(path.to_string()),
            None => Err(KeyError::NotFound),
        }
    }

    async fn create(&self, session: &str) -> Result<String, KeyError> {
        let collection: OwnedObjectPath = call(
            &self
                .proxy(SECRET_ROOT, "org.freedesktop.Secret.Service")
                .await?,
            "ReadAlias",
            &("default",),
        )
        .await
        .map_err(|e| safe_error(&e))?;
        if !valid_secret_path(collection.as_str()) {
            return Err(KeyError::Unavailable);
        }

        let locked_variant: OwnedVariant = {
            let proxy = Proxy::new(
                self.conn,
                self.owner.clone(),
                collection.to_string(),
                "org.freedesktop.DBus.Properties",
            )
            .await
            .map_err(|e| safe_error(&e))?;
            call(
                &proxy,
                "Get",
                &("org.freedesktop.Secret.Collection", "Locked"),
            )
            .await
            .map_err(|e| safe_error(&e))?
        };
        let locked = matches!(&*locked_variant, zbus::wire::Variant::Bool(true));
        if locked {
            return Err(KeyError::Locked);
        }

        match self.find().await {
            Ok(found) => return Ok(found),
            Err(KeyError::NotFound) => {}
            Err(e) => return Err(e),
        }

        let value = crate::random_bytes::<SECRET_SIZE>().map_err(KeyError::Other)?;
        let mut properties: HashMap<String, OwnedVariant> = HashMap::new();
        properties.insert(
            format!("{SECRET_API}Item.Label"),
            OwnedVariant::from(zbus::Str::from_static("axctl clipboard history key")),
        );
        properties.insert(
            format!("{SECRET_API}Item.Attributes"),
            OwnedVariant::from(secret_key_attributes()),
        );
        let secret = (
            zbus::ObjectPath::try_from(session).map_err(|_| KeyError::Unavailable)?,
            Vec::<u8>::new(),
            value,
            SECRET_MIME.to_string(),
        );
        let (item, prompt): (OwnedObjectPath, OwnedObjectPath) = call(
            &self
                .proxy(collection.as_str(), "org.freedesktop.Secret.Collection")
                .await?,
            "CreateItem",
            &(properties, secret, false),
        )
        .await
        .map_err(|e| safe_error(&e))?;

        if valid_secret_path(prompt.as_str()) {
            return Err(KeyError::Locked);
        }
        if prompt.as_str() != "/" || !valid_secret_path(item.as_str()) {
            return Err(KeyError::Unavailable);
        }
        let found = self.find().await?;
        if found != item.as_str() {
            return Err(KeyError::Invalid);
        }
        Ok(found)
    }
}

async fn bus_proxy(conn: &Connection) -> Result<Proxy<'static>, KeyError> {
    Proxy::new(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .await
    .map_err(|e| safe_error(&e))
}

async fn call<R>(
    proxy: &Proxy<'_>,
    method: &str,
    body: &(impl serde::Serialize + zbus::DynamicType),
) -> Result<R, zbus::Error>
where
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    match proxy
        .call_with_flags(method, MethodFlags::NO_AUTO_START, body)
        .await
    {
        Ok(Some(value)) => Ok(value),
        Ok(None) => Err(zbus::Error::Failure("missing reply".to_string())),
        Err(e) => Err(e),
    }
}

fn valid_secret_path(path: &str) -> bool {
    path != "/" && zbus::ObjectPath::try_from(path).is_ok()
}

fn safe_error(err: &zbus::Error) -> KeyError {
    if let zbus::Error::MethodError(name, _, _) = err {
        if name.as_str() == "org.freedesktop.Secret.Error.IsLocked" {
            return KeyError::Locked;
        }
    }
    KeyError::Unavailable
}
