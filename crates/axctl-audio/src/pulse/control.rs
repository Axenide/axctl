//! Control commands, mirroring Go `pulse/control.go`.

use std::time::Duration;

use super::client::Client;
use super::commands as cmd;
use super::errors::Result;
use super::info::INVALID_INDEX;
use super::types::CVolume;

impl Client {
    fn set_device_volume(
        &self,
        timeout: Duration,
        command: u32,
        name: &str,
        v: &[u32],
    ) -> Result<()> {
        self.ack(command, timeout, |e| {
            e.u32(INVALID_INDEX);
            e.str(name);
            e.cvolume(v);
        })
    }

    fn set_device_flag(&self, timeout: Duration, command: u32, name: &str, on: bool) -> Result<()> {
        self.ack(command, timeout, |e| {
            e.u32(INVALID_INDEX);
            e.str(name);
            e.boolean(on);
        })
    }

    pub fn set_sink_volume(&self, timeout: Duration, sink: &str, v: &[u32]) -> Result<()> {
        self.set_device_volume(timeout, cmd::CMD_SET_SINK_VOLUME, sink, v)
    }

    pub fn set_source_volume(&self, timeout: Duration, source: &str, v: &[u32]) -> Result<()> {
        self.set_device_volume(timeout, cmd::CMD_SET_SOURCE_VOLUME, source, v)
    }

    pub fn set_sink_mute(&self, timeout: Duration, sink: &str, mute: bool) -> Result<()> {
        self.set_device_flag(timeout, cmd::CMD_SET_SINK_MUTE, sink, mute)
    }

    pub fn set_source_mute(&self, timeout: Duration, source: &str, mute: bool) -> Result<()> {
        self.set_device_flag(timeout, cmd::CMD_SET_SOURCE_MUTE, source, mute)
    }

    pub fn suspend_sink(&self, timeout: Duration, sink: &str, suspend: bool) -> Result<()> {
        self.set_device_flag(timeout, cmd::CMD_SUSPEND_SINK, sink, suspend)
    }

    pub fn suspend_source(&self, timeout: Duration, source: &str, suspend: bool) -> Result<()> {
        self.set_device_flag(timeout, cmd::CMD_SUSPEND_SOURCE, source, suspend)
    }

    fn set_stream_volume(
        &self,
        timeout: Duration,
        command: u32,
        index: u32,
        v: &[u32],
    ) -> Result<()> {
        self.ack(command, timeout, |e| {
            e.u32(index);
            e.cvolume(v);
        })
    }

    fn set_stream_mute(
        &self,
        timeout: Duration,
        command: u32,
        index: u32,
        mute: bool,
    ) -> Result<()> {
        self.ack(command, timeout, |e| {
            e.u32(index);
            e.boolean(mute);
        })
    }

    pub fn set_sink_input_volume(&self, timeout: Duration, index: u32, v: &[u32]) -> Result<()> {
        self.set_stream_volume(timeout, cmd::CMD_SET_SINK_INPUT_VOLUME, index, v)
    }

    pub fn set_source_output_volume(&self, timeout: Duration, index: u32, v: &[u32]) -> Result<()> {
        self.need(22)?;
        self.set_stream_volume(timeout, cmd::CMD_SET_SOURCE_OUTPUT_VOLUME, index, v)
    }

    pub fn set_sink_input_mute(&self, timeout: Duration, index: u32, mute: bool) -> Result<()> {
        self.set_stream_mute(timeout, cmd::CMD_SET_SINK_INPUT_MUTE, index, mute)
    }

    pub fn set_source_output_mute(&self, timeout: Duration, index: u32, mute: bool) -> Result<()> {
        self.need(22)?;
        self.set_stream_mute(timeout, cmd::CMD_SET_SOURCE_OUTPUT_MUTE, index, mute)
    }

    fn move_stream(&self, timeout: Duration, command: u32, index: u32, device: &str) -> Result<()> {
        self.ack(command, timeout, |e| {
            e.u32(index);
            e.u32(INVALID_INDEX);
            e.str(device);
        })
    }

    pub fn move_sink_input(&self, timeout: Duration, index: u32, sink: &str) -> Result<()> {
        self.move_stream(timeout, cmd::CMD_MOVE_SINK_INPUT, index, sink)
    }

    pub fn move_source_output(&self, timeout: Duration, index: u32, source: &str) -> Result<()> {
        self.move_stream(timeout, cmd::CMD_MOVE_SOURCE_OUTPUT, index, source)
    }

    pub fn set_default_sink(&self, timeout: Duration, sink: &str) -> Result<()> {
        self.ack(cmd::CMD_SET_DEFAULT_SINK, timeout, |e| {
            e.str(sink);
        })
    }

    pub fn set_default_source(&self, timeout: Duration, source: &str) -> Result<()> {
        self.ack(cmd::CMD_SET_DEFAULT_SOURCE, timeout, |e| {
            e.str(source);
        })
    }

    pub fn set_card_profile(&self, timeout: Duration, card: &str, profile: &str) -> Result<()> {
        self.need(15)?;
        self.ack(cmd::CMD_SET_CARD_PROFILE, timeout, |e| {
            e.u32(INVALID_INDEX);
            e.str(card);
            e.str(profile);
        })
    }

    fn set_port(&self, timeout: Duration, command: u32, device: &str, port: &str) -> Result<()> {
        self.need(16)?;
        self.ack(command, timeout, |e| {
            e.u32(INVALID_INDEX);
            e.str(device);
            e.str(port);
        })
    }

    pub fn set_sink_port(&self, timeout: Duration, sink: &str, port: &str) -> Result<()> {
        self.set_port(timeout, cmd::CMD_SET_SINK_PORT, sink, port)
    }

    pub fn set_source_port(&self, timeout: Duration, source: &str, port: &str) -> Result<()> {
        self.set_port(timeout, cmd::CMD_SET_SOURCE_PORT, source, port)
    }

    pub fn kill_sink_input(&self, timeout: Duration, index: u32) -> Result<()> {
        self.ack(cmd::CMD_KILL_SINK_INPUT, timeout, |e| {
            e.u32(index);
        })
    }

    pub fn kill_source_output(&self, timeout: Duration, index: u32) -> Result<()> {
        self.ack(cmd::CMD_KILL_SOURCE_OUTPUT, timeout, |e| {
            e.u32(index);
        })
    }
}

pub type VolumeList = CVolume;
