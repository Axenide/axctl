use std::collections::HashMap;

use axctl_protocol::{f64_value, raw_value};
use serde::Serialize;
use serde_json::value::RawValue;
use zbus::proxy::MethodFlags;
use zbus::wire::{OwnedVariant, Variant};
use zbus::{Connection, Proxy};

use crate::convert::{
    ERR_UNSUPPORTED, as_bool, as_f64, as_i64, as_string, variant_to_json, variant_type_error,
};

pub const PLAYER_PREFIX: &str = "org.mpris.MediaPlayer2.";
pub const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";
pub const ROOT_IFACE: &str = "org.mpris.MediaPlayer2";
pub const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
pub const PROPERTIES_IFACE: &str = "org.freedesktop.DBus.Properties";
const BUS_IFACE: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";

#[derive(Debug, Clone)]
pub enum MprisError {
    Unsupported(String),
    Other(String),
}

impl MprisError {
    pub fn is_unsupported(&self) -> bool {
        matches!(self, Self::Unsupported(_))
    }
}

impl std::fmt::Display for MprisError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(msg) | Self::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for MprisError {}

fn unsupported(detail: String) -> MprisError {
    MprisError::Unsupported(format!("{ERR_UNSUPPORTED}: {detail}"))
}

fn is_unsupported_name(name: &str) -> bool {
    matches!(
        name,
        "org.freedesktop.DBus.Error.UnknownMethod"
            | "org.freedesktop.DBus.Error.UnknownInterface"
            | "org.freedesktop.DBus.Error.UnknownObject"
            | "org.freedesktop.DBus.Error.UnknownProperty"
            | "org.freedesktop.DBus.Error.PropertyReadOnly"
            | "org.freedesktop.DBus.Properties.Error.InterfaceNotFound"
            | "org.freedesktop.DBus.Properties.Error.PropertyNotFound"
            | "org.freedesktop.DBus.Properties.Error.ReadOnly"
            | "org.freedesktop.DBus.Error.NotSupported"
    )
}

fn map_call_error(err: zbus::Error) -> MprisError {
    match &err {
        zbus::Error::MethodError(name, ..) if is_unsupported_name(name.as_str()) => {
            unsupported(err.to_string())
        }
        _ => MprisError::Other(err.to_string()),
    }
}

pub(crate) async fn bus_proxy(conn: &Connection) -> Result<Proxy<'_>, MprisError> {
    Proxy::new(conn, BUS_IFACE, BUS_PATH, BUS_IFACE)
        .await
        .map_err(|e| MprisError::Other(e.to_string()))
}

pub(crate) async fn call_no_autostart<R>(
    proxy: &Proxy<'_>,
    method: &str,
    body: &(impl serde::Serialize + zbus::DynamicType),
) -> Result<Option<R>, MprisError>
where
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    proxy
        .call_with_flags(method, MethodFlags::NO_AUTO_START, body)
        .await
        .map_err(map_call_error)
}

pub async fn list_players(conn: &Connection) -> Result<Vec<String>, MprisError> {
    let proxy = bus_proxy(conn).await?;
    let names: Option<Vec<String>> = call_no_autostart(&proxy, "ListNames", &()).await?;
    let mut players: Vec<String> = names
        .unwrap_or_default()
        .into_iter()
        .filter_map(|name| {
            name.strip_prefix(PLAYER_PREFIX)
                .filter(|suffix| !suffix.is_empty())
                .map(str::to_string)
        })
        .collect();
    players.sort();
    Ok(players)
}

pub async fn get_name_owner(conn: &Connection, name: &str) -> Result<String, MprisError> {
    let proxy = bus_proxy(conn).await?;
    let owner: Option<String> = call_no_autostart(&proxy, "GetNameOwner", &(name,)).await?;
    Ok(owner.unwrap_or_default())
}

pub(crate) struct Endpoint {
    player_proxy: Proxy<'static>,
    props_proxy: Proxy<'static>,
}

impl Endpoint {
    pub(crate) async fn new(conn: &Connection, owner: &str) -> Result<Self, MprisError> {
        Ok(Self {
            player_proxy: Proxy::new_owned(
                conn.clone(),
                owner.to_string(),
                PLAYER_PATH,
                PLAYER_IFACE,
            )
            .await
            .map_err(|e| MprisError::Other(e.to_string()))?,
            props_proxy: Proxy::new_owned(
                conn.clone(),
                owner.to_string(),
                PLAYER_PATH,
                PROPERTIES_IFACE,
            )
            .await
            .map_err(|e| MprisError::Other(e.to_string()))?,
        })
    }

    async fn get_property(&self, iface: &str, name: &str) -> Result<OwnedVariant, MprisError> {
        let value: Option<OwnedVariant> =
            call_no_autostart(&self.props_proxy, "Get", &(iface, name)).await?;
        value.ok_or_else(|| MprisError::Other("missing D-Bus reply".to_string()))
    }

    async fn get_all(&self, iface: &str) -> Result<HashMap<String, OwnedVariant>, MprisError> {
        match call_no_autostart::<HashMap<String, OwnedVariant>>(
            &self.props_proxy,
            "GetAll",
            &(iface,),
        )
        .await
        {
            Ok(Some(map)) => Ok(map),
            Ok(None) => Ok(HashMap::new()),
            Err(e) if e.is_unsupported() => Ok(HashMap::new()),
            Err(e) => Err(e),
        }
    }

    async fn prop_string(&self, name: &str) -> Result<String, MprisError> {
        let variant = self.get_property(PLAYER_IFACE, name).await?;
        as_string(&variant).ok_or_else(|| MprisError::Other(variant_type_error(name, &variant)))
    }

    async fn prop_bool(&self, name: &str) -> Result<bool, MprisError> {
        let variant = self.get_property(PLAYER_IFACE, name).await?;
        as_bool(&variant).ok_or_else(|| MprisError::Other(variant_type_error(name, &variant)))
    }

    async fn prop_f64(&self, name: &str) -> Result<f64, MprisError> {
        let variant = self.get_property(PLAYER_IFACE, name).await?;
        as_f64(&variant).ok_or_else(|| MprisError::Other(variant_type_error(name, &variant)))
    }

    async fn prop_i64(&self, name: &str) -> Result<i64, MprisError> {
        let variant = self.get_property(PLAYER_IFACE, name).await?;
        as_i64(&variant).ok_or_else(|| MprisError::Other(variant_type_error(name, &variant)))
    }

    async fn require(&self, names: &[&str]) -> Result<(), MprisError> {
        for name in names {
            if !self.prop_bool(name).await? {
                return Err(unsupported(format!("{name} is false")));
            }
        }
        Ok(())
    }

    async fn mutate(
        &self,
        method: &str,
        body: &(impl serde::Serialize + zbus::DynamicType),
    ) -> Result<Option<Box<RawValue>>, MprisError> {
        let _: Option<()> = call_no_autostart(&self.player_proxy, method, body).await?;
        Ok(Some(raw_value(&true)))
    }

    async fn set_property(
        &self,
        name: &str,
        value: Variant<'_>,
    ) -> Result<Option<Box<RawValue>>, MprisError> {
        let _: Option<()> =
            call_no_autostart(&self.props_proxy, "Set", &(PLAYER_IFACE, name, value)).await?;
        Ok(Some(raw_value(&true)))
    }

    pub(crate) async fn info(&self, player: &str) -> Result<Option<Box<RawValue>>, MprisError> {
        let root = self.get_all(ROOT_IFACE).await?;
        let capabilities = self.get_all(PLAYER_IFACE).await?;
        let info = PlayerInfo {
            player: player.to_string(),
            identity: optional_string(&root, "Identity"),
            desktop_entry: optional_string(&root, "DesktopEntry"),
            can_control: optional_bool(&capabilities, "CanControl"),
            can_play: optional_bool(&capabilities, "CanPlay"),
            can_pause: optional_bool(&capabilities, "CanPause"),
            can_go_next: optional_bool(&capabilities, "CanGoNext"),
            can_go_previous: optional_bool(&capabilities, "CanGoPrevious"),
            can_seek: optional_bool(&capabilities, "CanSeek"),
        };
        Ok(Some(raw_value(&info)))
    }

    pub(crate) async fn execute(
        &self,
        action: &str,
        value: Option<&str>,
        key: &str,
    ) -> Result<Option<Box<RawValue>>, MprisError> {
        match action {
            "Metadata" => self.metadata(key).await,
            "Status" => Ok(Some(raw_value(&self.prop_string("PlaybackStatus").await?))),
            "Play" | "Pause" | "PlayPause" | "Stop" | "Next" | "Previous" => {
                self.transport(action).await
            }
            "Position" => self.position(value).await,
            "Volume" => self.volume(value).await,
            "Loop" => self.loop_status(value).await,
            "Shuffle" => self.shuffle(value).await,
            "Open" => {
                let Some(value) = value else {
                    return Err(MprisError::Other(
                        "MPRIS Open requires a URI or absolute file path".to_string(),
                    ));
                };
                let uri = media_uri(value)?;
                self.require(&["CanControl"]).await?;
                self.mutate("OpenUri", &(uri.as_str(),)).await
            }
            _ => Err(MprisError::Other(format!(
                "unknown MPRIS action \"{action}\""
            ))),
        }
    }

    async fn transport(&self, action: &str) -> Result<Option<Box<RawValue>>, MprisError> {
        self.require(&["CanControl"]).await?;
        let capability = match action {
            "Play" => Some("CanPlay"),
            "Pause" => Some("CanPause"),
            "Next" => Some("CanGoNext"),
            "Previous" => Some("CanGoPrevious"),
            "PlayPause" => {
                let status = self.prop_string("PlaybackStatus").await?;
                Some(if status == "Playing" {
                    "CanPause"
                } else {
                    "CanPlay"
                })
            }
            _ => None,
        };
        if let Some(capability) = capability {
            self.require(&[capability]).await?;
        }
        self.mutate(action, &()).await
    }

    async fn position(&self, value: Option<&str>) -> Result<Option<Box<RawValue>>, MprisError> {
        let Some(value) = value else {
            let micros = self.prop_i64("Position").await?;
            return Ok(Some(raw_value(&f64_value(micros as f64 / 1e6))));
        };
        let (seconds, relative) = parse_amount(value)?;
        let microseconds = (seconds * 1e6).round();
        if microseconds >= 9.223372036854776e18 || microseconds < -9.223372036854776e18 {
            return Err(MprisError::Other(format!(
                "MPRIS position out of range: \"{value}\""
            )));
        }
        self.require(&["CanControl", "CanSeek"]).await?;
        if relative {
            return self.mutate("Seek", &(microseconds as i64,)).await;
        }
        let metadata_variant = self.get_property(PLAYER_IFACE, "Metadata").await?;
        let track_id = match &*metadata_variant {
            Variant::Dict(dict) => dict
                .iter()
                .find(|(k, _)| matches!(k, Variant::Str(s) if s.as_str() == "mpris:trackid"))
                .and_then(|(_, v)| match v {
                    Variant::ObjectPath(p) => Some(p.to_string()),
                    Variant::Str(s) => Some(s.to_string()),
                    _ => None,
                }),
            _ => None,
        };
        let Some(track_id) = track_id else {
            return Err(unsupported("no valid current track ID".to_string()));
        };
        let path = zbus::ObjectPath::try_from(track_id.as_str())
            .map_err(|_| unsupported("no valid current track ID".to_string()))?;
        if path.as_str() == "/org/mpris/MediaPlayer2/TrackList/NoTrack" {
            return Err(unsupported("no valid current track ID".to_string()));
        }
        self.mutate("SetPosition", &(path, microseconds as i64))
            .await
    }

    async fn get_volume(&self) -> Result<f64, MprisError> {
        let volume = self.prop_f64("Volume").await?;
        if !volume.is_finite() {
            return Err(MprisError::Other("MPRIS volume is not finite".to_string()));
        }
        Ok(volume)
    }

    async fn volume(&self, value: Option<&str>) -> Result<Option<Box<RawValue>>, MprisError> {
        let Some(value) = value else {
            let volume = self.get_volume().await?;
            return Ok(Some(raw_value(&f64_value(volume))));
        };
        let (mut amount, relative) = parse_amount(value)?;
        self.require(&["CanControl"]).await?;
        if relative {
            let current = self.get_volume().await?;
            amount = (current + amount).max(0.0);
        }
        if !amount.is_finite() {
            return Err(MprisError::Other("MPRIS volume is not finite".to_string()));
        }
        self.set_property("Volume", Variant::F64(amount)).await
    }

    async fn loop_status(&self, value: Option<&str>) -> Result<Option<Box<RawValue>>, MprisError> {
        let Some(value) = value else {
            return Ok(Some(raw_value(&self.prop_string("LoopStatus").await?)));
        };
        let status = match value.trim().to_lowercase().as_str() {
            "none" => "None",
            "track" => "Track",
            "playlist" => "Playlist",
            _ => {
                return Err(MprisError::Other(format!(
                    "invalid MPRIS loop status \"{value}\": expected None, Track or Playlist"
                )));
            }
        };
        self.require(&["CanControl"]).await?;
        self.set_property("LoopStatus", Variant::Str(status.into()))
            .await
    }

    async fn shuffle(&self, value: Option<&str>) -> Result<Option<Box<RawValue>>, MprisError> {
        let Some(value) = value else {
            return Ok(Some(raw_value(&self.prop_bool("Shuffle").await?)));
        };
        self.require(&["CanControl"]).await?;
        let enabled = match value.trim().to_lowercase().as_str() {
            "on" => true,
            "off" => false,
            "toggle" => !self.prop_bool("Shuffle").await?,
            _ => {
                return Err(MprisError::Other(format!(
                    "invalid MPRIS shuffle value \"{value}\": expected On, Off or Toggle"
                )));
            }
        };
        self.set_property("Shuffle", Variant::Bool(enabled)).await
    }

    async fn metadata(&self, key: &str) -> Result<Option<Box<RawValue>>, MprisError> {
        let variant = self.get_property(PLAYER_IFACE, "Metadata").await?;
        let Variant::Dict(dict) = &*variant else {
            return Err(MprisError::Other(variant_type_error("Metadata", &variant)));
        };
        let lookup = |name: &str| -> Option<Variant<'_>> {
            dict.iter()
                .find(|(k, _)| matches!(k, Variant::Str(s) if s.as_str() == name))
                .map(|(_, v)| v.clone())
        };
        if key.is_empty() {
            let value = variant_to_json(&variant).map_err(MprisError::Other)?;
            return Ok(Some(raw_value(&value)));
        }
        let found = lookup(key).or_else(|| metadata_alias(key).and_then(|alias| lookup(alias)));
        let Some(found) = found else {
            return Err(unsupported(format!("metadata key \"{key}\" not found")));
        };
        let value = variant_to_json(&found).map_err(MprisError::Other)?;
        Ok(Some(raw_value(&value)))
    }
}

fn metadata_alias(key: &str) -> Option<&'static str> {
    Some(match key {
        "album" => "xesam:album",
        "albumArtist" => "xesam:albumArtist",
        "artUrl" => "mpris:artUrl",
        "artist" => "xesam:artist",
        "comment" => "xesam:comment",
        "composer" => "xesam:composer",
        "contentCreated" => "xesam:contentCreated",
        "discNumber" => "xesam:discNumber",
        "genre" => "xesam:genre",
        "length" => "mpris:length",
        "title" => "xesam:title",
        "trackid" => "mpris:trackid",
        "trackNumber" => "xesam:trackNumber",
        "url" => "xesam:url",
        _ => return None,
    })
}

fn optional_string(map: &HashMap<String, OwnedVariant>, name: &str) -> Option<String> {
    map.get(name).and_then(|v| as_string(v))
}

fn optional_bool(map: &HashMap<String, OwnedVariant>, name: &str) -> Option<bool> {
    map.get(name).and_then(|v| as_bool(v))
}

#[derive(Serialize)]
pub struct PlayerInfo {
    pub player: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    #[serde(rename = "desktopEntry", skip_serializing_if = "Option::is_none")]
    pub desktop_entry: Option<String>,
    #[serde(rename = "canControl", skip_serializing_if = "Option::is_none")]
    pub can_control: Option<bool>,
    #[serde(rename = "canPlay", skip_serializing_if = "Option::is_none")]
    pub can_play: Option<bool>,
    #[serde(rename = "canPause", skip_serializing_if = "Option::is_none")]
    pub can_pause: Option<bool>,
    #[serde(rename = "canGoNext", skip_serializing_if = "Option::is_none")]
    pub can_go_next: Option<bool>,
    #[serde(rename = "canGoPrevious", skip_serializing_if = "Option::is_none")]
    pub can_go_previous: Option<bool>,
    #[serde(rename = "canSeek", skip_serializing_if = "Option::is_none")]
    pub can_seek: Option<bool>,
}

/// Parses "<amount>[+|-]" where a trailing sign means relative.
pub fn parse_amount(value: &str) -> Result<(f64, bool), MprisError> {
    let trimmed = value.trim();
    let (input, relative, negative) = if let Some(unsigned) = trimmed.strip_suffix('+') {
        (unsigned, true, false)
    } else if let Some(unsigned) = trimmed.strip_suffix('-') {
        (unsigned, true, true)
    } else {
        (trimmed, false, false)
    };
    let amount: f64 = input.parse().map_err(|_| {
        MprisError::Other(format!(
            "invalid MPRIS amount \"{value}\": expected a nonnegative number with an optional trailing + or -"
        ))
    })?;
    if !amount.is_finite() || amount < 0.0 {
        return Err(MprisError::Other(format!(
            "invalid MPRIS amount \"{value}\": expected a nonnegative number with an optional trailing + or -"
        )));
    }
    Ok((if negative { -amount } else { amount }, relative))
}

pub fn media_uri(input: &str) -> Result<String, MprisError> {
    if input.starts_with('/') {
        return Ok(file_uri(input));
    }
    // Scheme check mirroring url.Parse + IsAbs + non-empty scheme.
    let Some(colon) = input.find(':') else {
        return Err(invalid_uri(input));
    };
    let scheme = &input[..colon];
    let valid_scheme = !scheme.is_empty()
        && scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.');
    if !valid_scheme {
        return Err(invalid_uri(input));
    }
    if scheme.eq_ignore_ascii_case("file") {
        let rest = &input[colon + 1..];
        if !rest.starts_with('/') {
            return Err(invalid_uri(input));
        }
    }
    Ok(input.to_string())
}

fn invalid_uri(input: &str) -> MprisError {
    MprisError::Other(format!(
        "invalid MPRIS URI or absolute file path \"{input}\""
    ))
}

fn file_uri(path: &str) -> String {
    let mut out = String::from("file://");
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'.'
            | b'_'
            | b'~'
            | b'$'
            | b'&'
            | b'+'
            | b','
            | b';'
            | b'='
            | b':'
            | b'@'
            | b'/' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_amount_cases() {
        assert_eq!(parse_amount("1.5").unwrap(), (1.5, false));
        assert_eq!(parse_amount("2+").unwrap(), (2.0, true));
        assert_eq!(parse_amount("2-").unwrap(), (-2.0, true));
        assert!(parse_amount("-1").is_err());
        assert!(parse_amount("abc").is_err());
        assert!(parse_amount("NaN").is_err());
    }

    #[test]
    fn media_uri_cases() {
        assert_eq!(media_uri("/tmp/a b.mp3").unwrap(), "file:///tmp/a%20b.mp3");
        assert_eq!(
            media_uri("https://example.com/x.mp3").unwrap(),
            "https://example.com/x.mp3"
        );
        assert!(media_uri("relative.mp3").is_err());
        assert!(media_uri("file:relative.mp3").is_err());
        assert_eq!(
            media_uri("/tmp/$&+,:;=@/a'b(1)*!.mp3").unwrap(),
            "file:///tmp/$&+,:;=@/a%27b%281%29%2A%21.mp3"
        );
        assert_eq!(
            media_uri("/tmp/a?b#c%d e.mp3").unwrap(),
            "file:///tmp/a%3Fb%23c%25d%20e.mp3"
        );
        assert_eq!(
            media_uri("/tmp/café.mp3").unwrap(),
            "file:///tmp/caf%C3%A9.mp3"
        );
    }
}
