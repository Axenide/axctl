//! Pulse backend: snapshot conversion and control ops, ported from
//! Go `pkg/audio/backend_pulse.go`.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::pulse::errors::{
    ERR_ACCESS, ERR_AUTH_KEY, ERR_CONNECTION_REFUSED, ERR_CONNECTION_TERMINATED, ERR_KILLED,
    ERR_NO_ENTITY, ERR_NOT_IMPLEMENTED, ERR_NOT_SUPPORTED, ERR_OBSOLETE, ERR_VERSION, PulseError,
};
use crate::pulse::info::{AVAILABLE_NO, device_state_name};
use crate::pulse::types::Proplist;
use crate::pulse::{Client, Options};
use crate::types::{
    Card, CardPort, ChannelVolume, Device, DeviceKind, ERR_NOT_FOUND, ERR_PERMISSION,
    ERR_UNAVAILABLE, ERR_UNSUPPORTED, Event, Port, Profile, ServerInfo, Snapshot, Stream,
    StreamKind,
};

pub const PULSE_CALL_TIMEOUT: Duration = Duration::from_secs(15);

pub struct PulseBackend {
    client: Mutex<Option<Client>>,
    connect_lock: Mutex<()>,
}

impl PulseBackend {
    pub fn new() -> Self {
        Self {
            client: Mutex::new(None),
            connect_lock: Mutex::new(()),
        }
    }

    pub fn name(&self) -> &'static str {
        "pulse"
    }

    pub fn close(&self) -> Result<(), String> {
        let mut guard = self.client.lock().unwrap();
        if let Some(client) = guard.take() {
            client.close();
        }
        Ok(())
    }

    fn client_for(&self, deadline: Instant) -> Result<Client, String> {
        {
            let guard = self.client.lock().unwrap();
            if let Some(client) = guard.as_ref() {
                if !client.is_failed() {
                    return Ok(client.clone());
                }
            }
        }
        let _connect_guard = self.connect_lock.lock().unwrap();
        {
            let mut guard = self.client.lock().unwrap();
            if let Some(client) = guard.as_ref() {
                if !client.is_failed() {
                    return Ok(client.clone());
                }
            }
            *guard = None;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let client = crate::pulse::connect(
            remaining,
            Options {
                name: "axctl".to_string(),
                ..Default::default()
            },
        )
        .map_err(|e| map_pulse_err(&e))?;
        let mut guard = self.client.lock().unwrap();
        *guard = Some(client.clone());
        Ok(client)
    }

    pub fn snapshot_at(&self, deadline: Instant) -> Result<Snapshot, String> {
        let remaining = |d: Instant| d.saturating_duration_since(Instant::now());
        let client = self.client_for(deadline)?;
        let to = remaining(deadline);
        let info = client.server_info(to).map_err(|e| map_pulse_err(&e))?;

        let mut snap = Snapshot {
            server: ServerInfo {
                name: info.name.clone(),
                version: info.version.clone(),
                protocol: client.version(),
                user: info.user.clone(),
                host: info.host.clone(),
                default_sink: info.default_sink.clone(),
                default_source: info.default_source.clone(),
                is_pipewire: info.name.contains("PipeWire"),
                backend: "pulse".to_string(),
            },
            ..Default::default()
        };

        let sinks = client
            .sinks(remaining(deadline))
            .map_err(|e| map_pulse_err(&e))?;
        let mut sink_names: HashMap<u32, String> = HashMap::new();
        for s in &sinks {
            snap.sinks
                .push(device_from_sink(s, s.name == info.default_sink));
            sink_names.insert(s.index, s.name.clone());
        }

        let sources = client
            .sources(remaining(deadline))
            .map_err(|e| map_pulse_err(&e))?;
        let mut source_names: HashMap<u32, String> = HashMap::new();
        for s in &sources {
            snap.sources
                .push(device_from_source(s, s.name == info.default_source));
            source_names.insert(s.index, s.name.clone());
        }

        let sink_inputs = client
            .sink_inputs(remaining(deadline))
            .map_err(|e| map_pulse_err(&e))?;
        for s in &sink_inputs {
            snap.streams.push(stream_from_sink_input(s, &sink_names));
        }

        let source_outputs = client
            .source_outputs(remaining(deadline))
            .map_err(|e| map_pulse_err(&e))?;
        for s in &source_outputs {
            snap.streams
                .push(stream_from_source_output(s, &source_names));
        }

        let cards = client
            .cards(remaining(deadline))
            .map_err(|e| map_pulse_err(&e))?;
        for c in &cards {
            snap.cards.push(card_from_pulse(c));
        }

        Ok(snap)
    }

    pub fn watch(
        &self,
        deadline: Instant,
        emit: &dyn Fn(Event),
        is_shutdown: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let client = self.client_for(deadline)?;
        let events = client
            .subscribe(crate::pulse::events::MASK_ALL, remaining)
            .map_err(|e| map_pulse_err(&e))?;
        loop {
            match events.recv_timeout(Duration::from_millis(200)) {
                Ok(ev) => {
                    emit(Event {
                        event_type: crate::pulse::events::event_type_name(ev.event_type),
                        facility: crate::pulse::events::facility_name(ev.facility),
                        index: ev.index,
                        backend: "pulse".to_string(),
                    });
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if is_shutdown() {
                        return Err("context canceled".to_string());
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    break;
                }
            }
        }
        if is_shutdown() {
            return Err("context canceled".to_string());
        }
        if let Some(err) = client.err() {
            return Err(map_pulse_err(&err));
        }
        Err(ERR_UNAVAILABLE.to_string())
    }

    pub fn set_device_volume(
        &self,
        deadline: Instant,
        kind: DeviceKind,
        name: &str,
        volume: f64,
    ) -> Result<(), String> {
        let client = self.client_for(deadline)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        match kind {
            DeviceKind::Sink => {
                let dev = client
                    .sink(remaining, name)
                    .map_err(|e| map_pulse_err(&e))?;
                map_pulse_err_result(client.set_sink_volume(
                    remaining,
                    name,
                    &scale_c_volume(&dev.volume, volume),
                ))
            }
            DeviceKind::Source => {
                let dev = client
                    .source(remaining, name)
                    .map_err(|e| map_pulse_err(&e))?;
                map_pulse_err_result(client.set_source_volume(
                    remaining,
                    name,
                    &scale_c_volume(&dev.volume, volume),
                ))
            }
        }
    }

    pub fn set_device_mute(
        &self,
        deadline: Instant,
        kind: DeviceKind,
        name: &str,
        muted: bool,
    ) -> Result<(), String> {
        let client = self.client_for(deadline)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let result = match kind {
            DeviceKind::Sink => client.set_sink_mute(remaining, name, muted),
            DeviceKind::Source => client.set_source_mute(remaining, name, muted),
        };
        map_pulse_err_result(result)
    }

    pub fn set_default_device(
        &self,
        deadline: Instant,
        kind: DeviceKind,
        name: &str,
    ) -> Result<(), String> {
        let client = self.client_for(deadline)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let result = match kind {
            DeviceKind::Sink => client.set_default_sink(remaining, name),
            DeviceKind::Source => client.set_default_source(remaining, name),
        };
        map_pulse_err_result(result)
    }

    pub fn set_device_port(
        &self,
        deadline: Instant,
        kind: DeviceKind,
        name: &str,
        port: &str,
    ) -> Result<(), String> {
        let client = self.client_for(deadline)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let result = match kind {
            DeviceKind::Sink => client.set_sink_port(remaining, name, port),
            DeviceKind::Source => client.set_source_port(remaining, name, port),
        };
        map_pulse_err_result(result)
    }

    pub fn suspend_device(
        &self,
        deadline: Instant,
        kind: DeviceKind,
        name: &str,
        suspend: bool,
    ) -> Result<(), String> {
        let client = self.client_for(deadline)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let info = client
            .server_info(remaining)
            .map_err(|e| map_pulse_err(&e))?;
        if info.name.contains("PipeWire") {
            return Err(format!(
                "{ERR_UNSUPPORTED}: suspend/resume is a no-op under pipewire-pulse"
            ));
        }
        let result = match kind {
            DeviceKind::Sink => client.suspend_sink(remaining, name, suspend),
            DeviceKind::Source => client.suspend_source(remaining, name, suspend),
        };
        map_pulse_err_result(result)
    }

    pub fn set_stream_volume(
        &self,
        deadline: Instant,
        kind: StreamKind,
        index: u32,
        volume: f64,
    ) -> Result<(), String> {
        let client = self.client_for(deadline)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let result = match kind {
            StreamKind::Playback => {
                let stream = client
                    .sink_input(remaining, index)
                    .map_err(|e| map_pulse_err(&e))?;
                client.set_sink_input_volume(
                    remaining,
                    index,
                    &scale_c_volume(&stream.volume, volume),
                )
            }
            StreamKind::Record => {
                let stream = client
                    .source_output(remaining, index)
                    .map_err(|e| map_pulse_err(&e))?;
                client.set_source_output_volume(
                    remaining,
                    index,
                    &scale_c_volume(&stream.volume, volume),
                )
            }
        };
        map_pulse_err_result(result)
    }

    pub fn set_stream_mute(
        &self,
        deadline: Instant,
        kind: StreamKind,
        index: u32,
        muted: bool,
    ) -> Result<(), String> {
        let client = self.client_for(deadline)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let result = match kind {
            StreamKind::Playback => client.set_sink_input_mute(remaining, index, muted),
            StreamKind::Record => client.set_source_output_mute(remaining, index, muted),
        };
        map_pulse_err_result(result)
    }

    pub fn move_stream(
        &self,
        deadline: Instant,
        kind: StreamKind,
        index: u32,
        device: &str,
    ) -> Result<(), String> {
        let client = self.client_for(deadline)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let result = match kind {
            StreamKind::Playback => client.move_sink_input(remaining, index, device),
            StreamKind::Record => client.move_source_output(remaining, index, device),
        };
        map_pulse_err_result(result)
    }

    pub fn kill_stream(
        &self,
        deadline: Instant,
        kind: StreamKind,
        index: u32,
    ) -> Result<(), String> {
        let client = self.client_for(deadline)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let result = match kind {
            StreamKind::Playback => client.kill_sink_input(remaining, index),
            StreamKind::Record => client.kill_source_output(remaining, index),
        };
        map_pulse_err_result(result)
    }

    pub fn set_card_profile(
        &self,
        deadline: Instant,
        card: &str,
        profile: &str,
    ) -> Result<(), String> {
        let client = self.client_for(deadline)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        map_pulse_err_result(client.set_card_profile(remaining, card, profile))
    }
}

fn map_pulse_err_result(result: Result<(), PulseError>) -> Result<(), String> {
    match result {
        Ok(()) => Ok(()),
        Err(e) => Err(map_pulse_err(&e)),
    }
}

pub fn map_pulse_err(err: &PulseError) -> String {
    match err {
        PulseError::Server(code) => match *code {
            ERR_NO_ENTITY => format!("{ERR_NOT_FOUND}: {err}"),
            ERR_ACCESS | ERR_AUTH_KEY => format!("{ERR_PERMISSION}: {err}"),
            ERR_NOT_SUPPORTED | ERR_NOT_IMPLEMENTED | ERR_OBSOLETE | ERR_VERSION => {
                format!("{ERR_UNSUPPORTED}: {err}")
            }
            ERR_CONNECTION_REFUSED | ERR_CONNECTION_TERMINATED | ERR_KILLED => {
                format!("{ERR_UNAVAILABLE}: {err}")
            }
            _ => format!("{err}"),
        },
        _ => format!("{ERR_UNAVAILABLE}: {err}"),
    }
}

fn copy_props(p: &Proplist) -> Option<std::collections::BTreeMap<String, String>> {
    if p.is_empty() {
        None
    } else {
        Some(p.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
    }
}

fn channel_volumes(vol: &[u32], cmap: &[u8]) -> Vec<ChannelVolume> {
    if vol.is_empty() {
        return Vec::new();
    }
    vol.iter()
        .enumerate()
        .map(|(i, v)| {
            let mut name = format!("channel-{}", i + 1);
            if i < cmap.len() {
                let s = crate::pulse::types::position_name(cmap[i]);
                if !s.is_empty() {
                    name = s;
                }
            }
            ChannelVolume {
                channel: name,
                value: *v,
                percent: *v as f64 / crate::pulse::types::VOLUME_NORM as f64 * 100.0,
                db: if *v > 0 {
                    Some(crate::pulse::types::volume_db(*v))
                } else {
                    None
                },
            }
        })
        .collect()
}

fn device_channels(cmap: &[u8], vol: &[u32]) -> i32 {
    if !cmap.is_empty() {
        cmap.len() as i32
    } else {
        vol.len() as i32
    }
}

fn card_index_or_zero(idx: u32) -> u32 {
    if idx == crate::pulse::info::INVALID_INDEX {
        0
    } else {
        idx
    }
}

fn convert_ports(ports: &[crate::pulse::info::Port]) -> Vec<Port> {
    ports
        .iter()
        .map(|p| Port {
            name: p.name.clone(),
            description: p.description.clone(),
            priority: p.priority,
            available: p.available != AVAILABLE_NO,
        })
        .collect()
}

fn volume_fraction(vol: &[u32]) -> f64 {
    if vol.is_empty() {
        0.0
    } else {
        crate::pulse::types::cvolume_avg(vol) as f64 / crate::pulse::types::VOLUME_NORM as f64
    }
}

fn device_from_sink(s: &crate::pulse::info::Sink, is_default: bool) -> Device {
    Device {
        id: s.name.clone(),
        index: s.index,
        name: s.name.clone(),
        description: s.description.clone(),
        kind: DeviceKind::Sink,
        backend: "pulse".to_string(),
        default: is_default,
        muted: s.mute,
        volume: volume_fraction(&s.volume),
        volumes: channel_volumes(&s.volume, &s.channel_map),
        channels: device_channels(&s.channel_map, &s.volume),
        sample_rate: s.sample_spec.rate,
        state: device_state_name(s.state).to_string(),
        driver: s.driver.clone(),
        monitor: false,
        card_index: card_index_or_zero(s.card),
        active_port: s.active_port.clone(),
        ports: convert_ports(&s.ports),
        base_volume: crate::pulse::types::volume_linear(s.base_volume),
        properties: copy_props(&s.properties),
    }
}

fn device_from_source(s: &crate::pulse::info::Source, is_default: bool) -> Device {
    Device {
        id: s.name.clone(),
        index: s.index,
        name: s.name.clone(),
        description: s.description.clone(),
        kind: DeviceKind::Source,
        backend: "pulse".to_string(),
        default: is_default,
        muted: s.mute,
        volume: volume_fraction(&s.volume),
        volumes: channel_volumes(&s.volume, &s.channel_map),
        channels: device_channels(&s.channel_map, &s.volume),
        sample_rate: s.sample_spec.rate,
        state: device_state_name(s.state).to_string(),
        driver: s.driver.clone(),
        monitor: !s.monitor_of_name.is_empty() || s.name.ends_with(".monitor"),
        card_index: card_index_or_zero(s.card),
        active_port: s.active_port.clone(),
        ports: convert_ports(&s.ports),
        base_volume: crate::pulse::types::volume_linear(s.base_volume),
        properties: copy_props(&s.properties),
    }
}

fn stream_application(props: &Proplist, fallback: &str) -> String {
    if let Some(v) = props.get("application.name") {
        if !v.is_empty() {
            return v.clone();
        }
    }
    if let Some(v) = props.get("media.name") {
        if !v.is_empty() {
            return v.clone();
        }
    }
    fallback.to_string()
}

fn prop(props: &Proplist, key: &str) -> String {
    props.get(key).cloned().unwrap_or_default()
}

fn stream_from_sink_input(
    s: &crate::pulse::info::SinkInput,
    device_names: &HashMap<u32, String>,
) -> Stream {
    Stream {
        index: s.index,
        kind: StreamKind::Playback,
        backend: "pulse".to_string(),
        name: s.name.clone(),
        application: stream_application(&s.properties, &s.name),
        binary: prop(&s.properties, "application.process.binary"),
        icon: prop(&s.properties, "application.icon_name"),
        media_name: prop(&s.properties, "media.name"),
        client_index: s.client,
        device_index: s.sink,
        device_name: device_names.get(&s.sink).cloned().unwrap_or_default(),
        muted: s.mute,
        corked: s.corked,
        has_volume: s.has_volume,
        volume_writable: s.volume_writable,
        volume: volume_fraction(&s.volume),
        volumes: channel_volumes(&s.volume, &s.channel_map),
        driver: s.driver.clone(),
        properties: copy_props(&s.properties),
    }
}

fn stream_from_source_output(
    s: &crate::pulse::info::SourceOutput,
    device_names: &HashMap<u32, String>,
) -> Stream {
    Stream {
        index: s.index,
        kind: StreamKind::Record,
        backend: "pulse".to_string(),
        name: s.name.clone(),
        application: stream_application(&s.properties, &s.name),
        binary: prop(&s.properties, "application.process.binary"),
        icon: prop(&s.properties, "application.icon_name"),
        media_name: prop(&s.properties, "media.name"),
        client_index: s.client,
        device_index: s.source,
        device_name: device_names.get(&s.source).cloned().unwrap_or_default(),
        muted: s.mute,
        corked: s.corked,
        has_volume: s.has_volume,
        volume_writable: s.volume_writable,
        volume: volume_fraction(&s.volume),
        volumes: channel_volumes(&s.volume, &s.channel_map),
        driver: s.driver.clone(),
        properties: copy_props(&s.properties),
    }
}

fn card_from_pulse(c: &crate::pulse::info::Card) -> Card {
    let properties = copy_props(&c.properties);
    let description = properties
        .as_ref()
        .and_then(|p| p.get("device.description").cloned())
        .unwrap_or_default();
    Card {
        index: c.index,
        name: c.name.clone(),
        description,
        backend: "pulse".to_string(),
        driver: c.driver.clone(),
        active_profile: c.active_profile.clone(),
        profiles: c
            .profiles
            .iter()
            .map(|p| Profile {
                name: p.name.clone(),
                description: p.description.clone(),
                sinks: p.sinks,
                sources: p.sources,
                priority: p.priority,
                available: p.available,
            })
            .collect(),
        ports: c
            .ports
            .iter()
            .map(|p| CardPort {
                name: p.name.clone(),
                description: p.description.clone(),
                direction: match p.direction {
                    1 => "output".to_string(),
                    2 => "input".to_string(),
                    _ => String::new(),
                },
                priority: p.priority,
                available: p.available != AVAILABLE_NO,
                profiles: present_vec(p.profiles.clone()),
            })
            .collect(),
        properties,
    }
}

fn present_vec(v: Vec<String>) -> Option<Vec<String>> {
    if v.is_empty() { None } else { Some(v) }
}

pub fn scale_c_volume(cur: &[u32], target: f64) -> Vec<u32> {
    let target_value = target * crate::pulse::types::VOLUME_NORM as f64;
    if cur.is_empty() {
        return vec![clamp_pulse_volume(target_value)];
    }
    let avg = crate::pulse::types::cvolume_avg(cur) as f64;
    cur.iter()
        .map(|v| {
            let nv = if avg > 0.0 {
                *v as f64 * target_value / avg
            } else {
                target_value
            };
            clamp_pulse_volume(nv)
        })
        .collect()
}

pub fn clamp_pulse_volume(v: f64) -> u32 {
    if v <= 0.0 {
        0
    } else if v >= crate::pulse::types::VOLUME_MAX as f64 {
        crate::pulse::types::VOLUME_MAX
    } else {
        v as u32
    }
}
