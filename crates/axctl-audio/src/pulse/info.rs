//! Info structures and queries, mirroring Go `pulse/info.go`.

use std::time::Duration;

use super::client::Client;
use super::commands as cmd;
use super::errors::Result;
use super::tagstruct::Decoder;
use super::types::*;

pub const INVALID_INDEX: u32 = 0xFFFF_FFFF;

pub fn device_state_name(s: u32) -> &'static str {
    match s {
        0 => "running",
        1 => "idle",
        2 => "suspended",
        _ => "invalid",
    }
}

pub type Availability = u32;
pub const AVAILABLE_UNKNOWN: Availability = 0;
pub const AVAILABLE_NO: Availability = 1;
pub const AVAILABLE_YES: Availability = 2;

#[derive(Debug, Clone, Default)]
pub struct Port {
    pub name: String,
    pub description: String,
    pub priority: u32,
    pub available: Availability,
    pub availability_group: String,
    pub port_type: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Sink {
    pub index: u32,
    pub name: String,
    pub description: String,
    pub sample_spec: SampleSpec,
    pub channel_map: ChannelMap,
    pub owner_module: u32,
    pub volume: CVolume,
    pub mute: bool,
    pub monitor_source: u32,
    pub monitor_source_name: String,
    pub latency_us: u64,
    pub driver: String,
    #[allow(dead_code)]
    pub flags: u32,
    pub properties: Proplist,
    pub configured_latency_us: u64,
    pub base_volume: u32,
    pub state: u32,
    #[allow(dead_code)]
    pub volume_steps: u32,
    pub card: u32,
    pub ports: Vec<Port>,
    pub active_port: String,
    #[allow(dead_code)]
    pub formats: Vec<FormatInfo>,
}

#[derive(Debug, Clone, Default)]
pub struct Source {
    pub index: u32,
    pub name: String,
    pub description: String,
    pub sample_spec: SampleSpec,
    pub channel_map: ChannelMap,
    pub owner_module: u32,
    pub volume: CVolume,
    pub mute: bool,
    pub monitor_of: u32,
    pub monitor_of_name: String,
    pub latency_us: u64,
    pub driver: String,
    #[allow(dead_code)]
    pub flags: u32,
    pub properties: Proplist,
    pub configured_latency_us: u64,
    pub base_volume: u32,
    pub state: u32,
    #[allow(dead_code)]
    pub volume_steps: u32,
    pub card: u32,
    pub ports: Vec<Port>,
    pub active_port: String,
    #[allow(dead_code)]
    pub formats: Vec<FormatInfo>,
}

struct DeviceRaw {
    index: u32,
    name: String,
    description: String,
    spec: SampleSpec,
    cmap: ChannelMap,
    module: u32,
    volume: CVolume,
    mute: bool,
    monitor: u32,
    monitor_name: String,
    latency_us: u64,
    driver: String,
    flags: u32,
    props: Proplist,
    configured_us: u64,
    base: u32,
    state: u32,
    steps: u32,
    card: u32,
    ports: Vec<Port>,
    active: String,
    formats: Vec<FormatInfo>,
}

fn decode_device(c: &Client, d: &mut Decoder, formats_version: i32) -> DeviceRaw {
    let mut v = DeviceRaw {
        index: d.u32(),
        name: d.opt_str(),
        description: d.opt_str(),
        spec: d.sample_spec(),
        cmap: d.channel_map(),
        module: d.u32(),
        volume: d.cvolume(),
        mute: d.boolean(),
        monitor: d.u32(),
        monitor_name: d.opt_str(),
        latency_us: d.usec(),
        driver: d.opt_str(),
        flags: d.u32(),
        props: Proplist::new(),
        configured_us: 0,
        base: 0,
        state: 1,
        steps: 0,
        card: INVALID_INDEX,
        ports: Vec::new(),
        active: String::new(),
        formats: Vec::new(),
    };
    if c.version() >= 13 {
        v.props = d.proplist();
        v.configured_us = d.usec();
    }
    if c.version() >= 15 {
        v.base = d.volume();
        v.state = d.u32();
        v.steps = d.u32();
        v.card = d.u32();
    }
    if c.version() >= 16 {
        let n = d.u32();
        for _ in 0..n {
            if d.err.is_some() {
                break;
            }
            let mut p = Port {
                name: d.opt_str(),
                description: d.opt_str(),
                priority: d.u32(),
                ..Default::default()
            };
            if c.version() >= 24 {
                p.available = d.u32();
            }
            if c.version() >= 34 {
                p.availability_group = d.opt_str();
                p.port_type = d.u32();
            }
            v.ports.push(p);
        }
        v.active = d.opt_str();
    }
    if c.version() >= formats_version {
        v.formats = decode_formats(d);
    }
    v
}

fn decode_formats(d: &mut Decoder) -> Vec<FormatInfo> {
    let n = d.u8() as usize;
    let mut out = Vec::new();
    for _ in 0..n {
        if d.err.is_some() {
            break;
        }
        out.push(d.format_info());
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct SinkInput {
    pub index: u32,
    pub name: String,
    pub owner_module: u32,
    pub client: u32,
    pub sink: u32,
    pub sample_spec: SampleSpec,
    pub channel_map: ChannelMap,
    pub volume: CVolume,
    pub buffer_latency_us: u64,
    pub sink_latency_us: u64,
    pub resample_method: String,
    pub driver: String,
    pub mute: bool,
    pub properties: Proplist,
    pub corked: bool,
    pub has_volume: bool,
    pub volume_writable: bool,
    pub format: FormatInfo,
}

#[derive(Debug, Clone, Default)]
pub struct SourceOutput {
    pub index: u32,
    pub name: String,
    pub owner_module: u32,
    pub client: u32,
    pub source: u32,
    pub sample_spec: SampleSpec,
    pub channel_map: ChannelMap,
    pub buffer_latency_us: u64,
    pub source_latency_us: u64,
    pub resample_method: String,
    pub driver: String,
    pub properties: Proplist,
    pub corked: bool,
    pub volume: CVolume,
    pub mute: bool,
    pub has_volume: bool,
    pub volume_writable: bool,
    pub format: FormatInfo,
}

#[derive(Debug, Clone, Default)]
pub struct Profile {
    pub name: String,
    pub description: String,
    pub sinks: u32,
    pub sources: u32,
    pub priority: u32,
    pub available: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CardPort {
    pub name: String,
    pub description: String,
    pub priority: u32,
    pub available: Availability,
    pub direction: u8,
    pub properties: Proplist,
    pub profiles: Vec<String>,
    #[allow(dead_code)]
    pub latency_offset_us: i64,
    #[allow(dead_code)]
    pub availability_group: String,
    #[allow(dead_code)]
    pub port_type: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Card {
    pub index: u32,
    pub name: String,
    pub owner_module: u32,
    pub driver: String,
    pub profiles: Vec<Profile>,
    pub active_profile: String,
    pub properties: Proplist,
    pub ports: Vec<CardPort>,
}

fn decode_sink_input(c: &Client, d: &mut Decoder) -> SinkInput {
    let mut v = SinkInput {
        index: d.u32(),
        name: d.opt_str(),
        owner_module: d.u32(),
        client: d.u32(),
        sink: d.u32(),
        sample_spec: d.sample_spec(),
        channel_map: d.channel_map(),
        volume: d.cvolume(),
        buffer_latency_us: d.usec(),
        sink_latency_us: d.usec(),
        resample_method: d.opt_str(),
        driver: d.opt_str(),
        has_volume: true,
        volume_writable: true,
        ..Default::default()
    };
    v.mute = d.boolean();
    v.properties = d.proplist();
    if c.version() >= 19 {
        v.corked = d.boolean();
    }
    if c.version() >= 20 {
        v.has_volume = d.boolean();
        v.volume_writable = d.boolean();
    }
    if c.version() >= 21 {
        v.format = d.format_info();
    }
    v
}

fn decode_source_output(c: &Client, d: &mut Decoder) -> SourceOutput {
    let mut v = SourceOutput {
        index: d.u32(),
        name: d.opt_str(),
        owner_module: d.u32(),
        client: d.u32(),
        source: d.u32(),
        sample_spec: d.sample_spec(),
        channel_map: d.channel_map(),
        buffer_latency_us: d.usec(),
        source_latency_us: d.usec(),
        resample_method: d.opt_str(),
        driver: d.opt_str(),
        ..Default::default()
    };
    v.properties = d.proplist();
    if c.version() >= 19 {
        v.corked = d.boolean();
    }
    if c.version() >= 22 {
        v.volume = d.cvolume();
        v.mute = d.boolean();
        v.has_volume = d.boolean();
        v.volume_writable = d.boolean();
        v.format = d.format_info();
    }
    v
}

fn decode_card(c: &Client, d: &mut Decoder) -> Card {
    let mut v = Card {
        index: d.u32(),
        name: d.opt_str(),
        owner_module: d.u32(),
        driver: d.opt_str(),
        ..Default::default()
    };
    let n = d.u32();
    for _ in 0..n {
        if d.err.is_some() {
            break;
        }
        let mut p = Profile {
            name: d.opt_str(),
            description: d.opt_str(),
            sinks: d.u32(),
            sources: d.u32(),
            priority: d.u32(),
            available: true,
        };
        if c.version() >= 29 {
            p.available = d.u32() != 0;
        }
        v.profiles.push(p);
    }
    v.active_profile = d.opt_str();
    v.properties = d.proplist();
    if c.version() < 26 {
        return v;
    }
    let n = d.u32();
    for _ in 0..n {
        if d.err.is_some() {
            break;
        }
        let mut p = CardPort {
            name: d.opt_str(),
            description: d.opt_str(),
            priority: d.u32(),
            available: d.u32(),
            direction: d.u8(),
            properties: d.proplist(),
            ..Default::default()
        };
        let m = d.u32();
        for _ in 0..m {
            if d.err.is_some() {
                break;
            }
            p.profiles.push(d.opt_str());
        }
        if c.version() >= 27 {
            p.latency_offset_us = d.s64() as i64;
        }
        if c.version() >= 34 {
            p.availability_group = d.opt_str();
            p.port_type = d.u32();
        }
        v.ports.push(p);
    }
    v
}

fn list<T, F: Fn(&mut Decoder) -> T>(
    c: &Client,
    command: u32,
    timeout: Duration,
    decode: F,
) -> Result<Vec<T>> {
    let mut d = c.request(command, timeout, |_| {})?;
    let mut out = Vec::new();
    while !d.is_empty() && d.err.is_none() {
        out.push(decode(&mut d));
    }
    d.finish()?;
    Ok(out)
}

fn one<T, F: Fn(&mut Decoder) -> T>(
    c: &Client,
    command: u32,
    timeout: Duration,
    index: u32,
    name: &str,
    named: bool,
    decode: F,
) -> Result<T> {
    let mut d = c.request(command, timeout, |e| {
        e.u32(index);
        if named {
            e.opt_str(name);
        }
    })?;
    let v = decode(&mut d);
    d.finish()?;
    Ok(v)
}

impl Client {
    pub fn sinks(&self, timeout: Duration) -> Result<Vec<Sink>> {
        list(self, cmd::CMD_GET_SINK_INFO_LIST, timeout, |d| {
            let v = decode_device(self, d, 21);
            Sink {
                index: v.index,
                name: v.name,
                description: v.description,
                sample_spec: v.spec,
                channel_map: v.cmap,
                owner_module: v.module,
                volume: v.volume,
                mute: v.mute,
                monitor_source: v.monitor,
                monitor_source_name: v.monitor_name,
                latency_us: v.latency_us,
                driver: v.driver,
                flags: v.flags,
                properties: v.props,
                configured_latency_us: v.configured_us,
                base_volume: v.base,
                state: v.state,
                volume_steps: v.steps,
                card: v.card,
                ports: v.ports,
                active_port: v.active,
                formats: v.formats,
            }
        })
    }

    pub fn sink(&self, timeout: Duration, name: &str) -> Result<Sink> {
        one(
            self,
            cmd::CMD_GET_SINK_INFO,
            timeout,
            INVALID_INDEX,
            name,
            true,
            |d| {
                let v = decode_device(self, d, 21);
                Sink {
                    index: v.index,
                    name: v.name,
                    description: v.description,
                    sample_spec: v.spec,
                    channel_map: v.cmap,
                    owner_module: v.module,
                    volume: v.volume,
                    mute: v.mute,
                    monitor_source: v.monitor,
                    monitor_source_name: v.monitor_name,
                    latency_us: v.latency_us,
                    driver: v.driver,
                    flags: v.flags,
                    properties: v.props,
                    configured_latency_us: v.configured_us,
                    base_volume: v.base,
                    state: v.state,
                    volume_steps: v.steps,
                    card: v.card,
                    ports: v.ports,
                    active_port: v.active,
                    formats: v.formats,
                }
            },
        )
    }

    pub fn sources(&self, timeout: Duration) -> Result<Vec<Source>> {
        list(self, cmd::CMD_GET_SOURCE_INFO_LIST, timeout, |d| {
            let v = decode_device(self, d, 22);
            Source {
                index: v.index,
                name: v.name,
                description: v.description,
                sample_spec: v.spec,
                channel_map: v.cmap,
                owner_module: v.module,
                volume: v.volume,
                mute: v.mute,
                monitor_of: v.monitor,
                monitor_of_name: v.monitor_name,
                latency_us: v.latency_us,
                driver: v.driver,
                flags: v.flags,
                properties: v.props,
                configured_latency_us: v.configured_us,
                base_volume: v.base,
                state: v.state,
                volume_steps: v.steps,
                card: v.card,
                ports: v.ports,
                active_port: v.active,
                formats: v.formats,
            }
        })
    }

    pub fn source(&self, timeout: Duration, name: &str) -> Result<Source> {
        one(
            self,
            cmd::CMD_GET_SOURCE_INFO,
            timeout,
            INVALID_INDEX,
            name,
            true,
            |d| {
                let v = decode_device(self, d, 22);
                Source {
                    index: v.index,
                    name: v.name,
                    description: v.description,
                    sample_spec: v.spec,
                    channel_map: v.cmap,
                    owner_module: v.module,
                    volume: v.volume,
                    mute: v.mute,
                    monitor_of: v.monitor,
                    monitor_of_name: v.monitor_name,
                    latency_us: v.latency_us,
                    driver: v.driver,
                    flags: v.flags,
                    properties: v.props,
                    configured_latency_us: v.configured_us,
                    base_volume: v.base,
                    state: v.state,
                    volume_steps: v.steps,
                    card: v.card,
                    ports: v.ports,
                    active_port: v.active,
                    formats: v.formats,
                }
            },
        )
    }

    pub fn sink_inputs(&self, timeout: Duration) -> Result<Vec<SinkInput>> {
        list(self, cmd::CMD_GET_SINK_INPUT_INFO_LIST, timeout, |d| {
            decode_sink_input(self, d)
        })
    }

    pub fn sink_input(&self, timeout: Duration, index: u32) -> Result<SinkInput> {
        one(
            self,
            cmd::CMD_GET_SINK_INPUT_INFO,
            timeout,
            index,
            "",
            false,
            |d| decode_sink_input(self, d),
        )
    }

    pub fn source_outputs(&self, timeout: Duration) -> Result<Vec<SourceOutput>> {
        list(self, cmd::CMD_GET_SOURCE_OUTPUT_INFO_LIST, timeout, |d| {
            decode_source_output(self, d)
        })
    }

    pub fn source_output(&self, timeout: Duration, index: u32) -> Result<SourceOutput> {
        one(
            self,
            cmd::CMD_GET_SOURCE_OUTPUT_INFO,
            timeout,
            index,
            "",
            false,
            |d| decode_source_output(self, d),
        )
    }

    pub fn cards(&self, timeout: Duration) -> Result<Vec<Card>> {
        self.need(15)?;
        list(self, cmd::CMD_GET_CARD_INFO_LIST, timeout, |d| {
            decode_card(self, d)
        })
    }

    pub fn card(&self, timeout: Duration, name: &str) -> Result<Card> {
        self.need(15)?;
        one(
            self,
            cmd::CMD_GET_CARD_INFO,
            timeout,
            INVALID_INDEX,
            name,
            true,
            |d| decode_card(self, d),
        )
    }
}
