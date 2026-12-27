//! ServerInfo query, mirroring Go `pulse/server.go`.

use std::time::Duration;

use super::client::Client;
use super::commands as cmd;
use super::errors::Result;
use super::types::{ChannelMap, Proplist, SampleSpec};

#[derive(Debug, Clone, Default)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub user: String,
    pub host: String,
    pub sample_spec: SampleSpec,
    pub channel_map: ChannelMap,
    pub default_sink: String,
    pub default_source: String,
    pub cookie: u32,
    pub properties: Proplist,
}

impl Client {
    pub fn server_info(&self, timeout: Duration) -> Result<ServerInfo> {
        let mut d = self.request(cmd::CMD_GET_SERVER_INFO, timeout, |_| {})?;
        let mut s = ServerInfo {
            name: d.str(),
            version: d.str(),
            user: d.opt_str(),
            host: d.opt_str(),
            sample_spec: d.sample_spec(),
            default_sink: d.opt_str(),
            default_source: d.opt_str(),
            cookie: d.u32(),
            ..Default::default()
        };
        if self.version() >= 15 {
            s.channel_map = d.channel_map();
        }
        d.finish()?;
        Ok(s)
    }
}
