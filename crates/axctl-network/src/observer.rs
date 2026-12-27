//! Netlink observer: rtnetlink link/address/route dumps plus nl80211
//! interface/scan queries, mirroring Go `observer_netlink.go`
//! (vishvananda/netlink + mdlayher/wifi replaced by raw sockets).

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::FromRawFd;
use std::os::unix::io::AsRawFd;
use std::sync::Mutex;

use crate::rfkill::go_errno;
use crate::types::{
    AccessPoint, Device, DeviceKind, ERR_NOT_FOUND, ERR_PERMISSION, ERR_UNAVAILABLE, Route,
};

pub const BACKEND_NETLINK: &str = "netlink";

const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
const NLM_F_REQUEST: u16 = 0x01;
const NLM_F_DUMP: u16 = 0x300;

const RTM_NEWLINK: u16 = 16;
const RTM_DELLINK: u16 = 17;
const RTM_GETLINK: u16 = 18;
const RTM_NEWADDR: u16 = 20;
const RTM_DELADDR: u16 = 21;
const RTM_GETADDR: u16 = 22;
const RTM_GETROUTE: u16 = 26;

struct NlMessage {
    msg_type: u16,
    payload: Vec<u8>,
}

fn align4(n: usize) -> usize {
    (n + 3) & !3
}

fn parse_messages(buf: &[u8]) -> Vec<NlMessage> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + 16 <= buf.len() {
        let len = u32::from_ne_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) as usize;
        if len < 16 || off + len > buf.len() {
            break;
        }
        let typ = u16::from_ne_bytes([buf[off + 4], buf[off + 5]]);
        out.push(NlMessage {
            msg_type: typ,
            payload: buf[off + 16..off + len].to_vec(),
        });
        off += align4(len);
    }
    out
}

fn parse_attrs(buf: &[u8]) -> Vec<(u16, Vec<u8>)> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + 4 <= buf.len() {
        let len = u16::from_ne_bytes([buf[off], buf[off + 1]]) as usize;
        let typ = u16::from_ne_bytes([buf[off + 2], buf[off + 3]]) & 0x3FFF;
        if len < 4 || off + len > buf.len() {
            break;
        }
        out.push((typ, buf[off + 4..off + len].to_vec()));
        off += align4(len);
    }
    out
}

fn attr_u8(attrs: &[(u16, Vec<u8>)], want: u16) -> Option<u8> {
    attrs
        .iter()
        .find(|(t, _)| *t == want)
        .and_then(|(_, v)| v.first().copied())
}

fn attr_u32(attrs: &[(u16, Vec<u8>)], want: u16) -> Option<u32> {
    attrs.iter().find(|(t, _)| *t == want).and_then(|(_, v)| {
        if v.len() >= 4 {
            Some(u32::from_ne_bytes([v[0], v[1], v[2], v[3]]))
        } else {
            None
        }
    })
}

fn attr_str(attrs: &[(u16, Vec<u8>)], want: u16) -> Option<String> {
    attrs.iter().find(|(t, _)| *t == want).map(|(_, v)| {
        let end = v.iter().position(|&b| b == 0).unwrap_or(v.len());
        String::from_utf8_lossy(&v[..end]).into_owned()
    })
}

fn errno_text(code: i32) -> String {
    go_errno(&io::Error::from_raw_os_error(code))
}

struct NlSocket {
    fd: i32,
    seq: u32,
}

impl NlSocket {
    fn new(protocol: i32) -> Result<Self, String> {
        let fd = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_RAW, protocol) };
        if fd < 0 {
            return Err(go_errno(&io::Error::last_os_error()));
        }
        Ok(Self { fd, seq: 0 })
    }

    fn close(&self) {
        unsafe { libc::close(self.fd) };
    }

    fn send(&mut self, msg_type: u16, flags: u16, payload: &[u8]) -> Result<(), String> {
        self.seq += 1;
        let seq = self.seq;
        let len = 16 + payload.len();
        let mut buf = vec![0u8; len];
        buf[0..4].copy_from_slice(&(len as u32).to_ne_bytes());
        buf[4..6].copy_from_slice(&msg_type.to_ne_bytes());
        buf[6..8].copy_from_slice(&flags.to_ne_bytes());
        buf[8..12].copy_from_slice(&seq.to_ne_bytes());
        // pid = 0 (kernel-assigned port id is fine for dumps)
        buf[16..].copy_from_slice(payload);
        let mut sockaddr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        sockaddr.nl_family = libc::AF_NETLINK as u16;
        let n = unsafe {
            libc::sendto(
                self.fd,
                buf.as_ptr() as *const libc::c_void,
                buf.len(),
                0,
                (&sockaddr as *const libc::sockaddr_nl) as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_nl>() as u32,
            )
        };
        if n < 0 {
            return Err(go_errno(&io::Error::last_os_error()));
        }
        Ok(())
    }

    fn recv(&self, timeout_ms: i32) -> Result<Vec<u8>, String> {
        let mut pfd = libc::pollfd {
            fd: self.fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let prc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if prc <= 0 {
            return Err("timed out waiting for netlink reply".to_string());
        }
        let mut buf = vec![0u8; 16 << 20];
        let mut iov = libc::iovec {
            iov_base: buf.as_mut_ptr() as *mut libc::c_void,
            iov_len: buf.len(),
        };
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        let n = unsafe { libc::recvmsg(self.fd, &mut msg, 0) };
        if n < 0 {
            return Err(go_errno(&io::Error::last_os_error()));
        }
        if msg.msg_flags & libc::MSG_TRUNC != 0 {
            return Err("netlink reply truncated".to_string());
        }
        buf.truncate(n as usize);
        Ok(buf)
    }

    /// Sends a dump request and collects all multipart responses.
    fn dump(&mut self, msg_type: u16, payload: &[u8]) -> Result<Vec<NlMessage>, String> {
        let seq_before = self.seq + 1;
        self.send(msg_type, NLM_F_REQUEST | NLM_F_DUMP, payload)?;
        let mut out = Vec::new();
        loop {
            let buf = self.recv(5000)?;
            for msg in parse_messages(&buf) {
                match msg.msg_type {
                    NLMSG_DONE => return Ok(out),
                    NLMSG_ERROR => {
                        if msg.payload.len() >= 4 {
                            let code = i32::from_ne_bytes([
                                msg.payload[0],
                                msg.payload[1],
                                msg.payload[2],
                                msg.payload[3],
                            ]);
                            if code == 0 {
                                continue;
                            }
                            return Err(errno_text(-code));
                        }
                        return Err("netlink error".to_string());
                    }
                    _ => {
                        let _ = seq_before;
                        out.push(msg);
                    }
                }
            }
        }
    }

    fn request(
        &mut self,
        msg_type: u16,
        flags_extra: u16,
        payload: &[u8],
    ) -> Result<Vec<NlMessage>, String> {
        self.send(msg_type, NLM_F_REQUEST | flags_extra, payload)?;
        let buf = self.recv(5000)?;
        let mut out = Vec::new();
        for msg in parse_messages(&buf) {
            match msg.msg_type {
                NLMSG_ERROR => {
                    if msg.payload.len() >= 4 {
                        let code = i32::from_ne_bytes([
                            msg.payload[0],
                            msg.payload[1],
                            msg.payload[2],
                            msg.payload[3],
                        ]);
                        if code != 0 {
                            return Err(errno_text(-code));
                        }
                    }
                }
                NLMSG_DONE => {}
                _ => out.push(msg),
            }
        }
        Ok(out)
    }
}

impl Drop for NlSocket {
    fn drop(&mut self) {
        self.close();
    }
}

fn oper_state_name(v: u8) -> &'static str {
    match v {
        0 => "unknown",
        1 => "notpresent",
        2 => "down",
        3 => "lowerlayerdown",
        4 => "testing",
        5 => "dormant",
        6 => "up",
        _ => "unknown",
    }
}

fn format_mac(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn ip_string(bytes: &[u8]) -> String {
    if bytes.len() == 4 {
        IpAddr::V4(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3])).to_string()
    } else if bytes.len() == 16 {
        let mut octets = [0u8; 16];
        octets.copy_from_slice(bytes);
        IpAddr::V6(Ipv6Addr::from(octets)).to_string()
    } else {
        String::new()
    }
}

pub fn infer_kind_pub(name: &str, link_type: &str, is_loopback: bool, is_wifi: bool) -> DeviceKind {
    infer_kind(name, link_type, is_loopback, is_wifi)
}

fn infer_kind(name: &str, link_type: &str, is_loopback: bool, is_wifi: bool) -> DeviceKind {
    if name == "lo" || is_loopback {
        return DeviceKind::Loopback;
    }
    if is_wifi {
        return DeviceKind::Wifi;
    }
    match link_type.to_lowercase().as_str() {
        "wireless" | "wlan" => return DeviceKind::Wifi,
        "bond" => return DeviceKind::Bond,
        "bridge" => return DeviceKind::Bridge,
        "tun" | "tap" | "wireguard" | "vxlan" | "veth" | "ipip" | "sit" | "gre" | "gretap" => {
            return DeviceKind::Tunnel;
        }
        "vlan" => return DeviceKind::Ethernet,
        "device" | "ether" | "ethernet" => return DeviceKind::Ethernet,
        _ => {}
    }
    if name.starts_with("wlan") || name.starts_with("wl") {
        return DeviceKind::Wifi;
    }
    if name.starts_with("bond") {
        return DeviceKind::Bond;
    }
    if name.starts_with("eth") || name.starts_with("en") {
        return DeviceKind::Ethernet;
    }
    DeviceKind::Other
}

pub struct Observer {
    wifi: Mutex<Option<Result<(), String>>>,
}

impl Default for Observer {
    fn default() -> Self {
        Self::new()
    }
}

impl Observer {
    pub fn new() -> Self {
        Self {
            wifi: Mutex::new(None),
        }
    }

    fn wifi_conn(&self) -> Result<(), String> {
        let mut guard = self.wifi.lock().unwrap();
        if guard.is_none() {
            match Nl80211::open() {
                Ok(nl) => {
                    drop(nl);
                    *guard = Some(Ok(()));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Result<(Vec<Device>, Vec<Route>), String> {
        let mut sock = NlSocket::new(0)?;
        let link_msgs = sock.dump(RTM_GETLINK, &[0u8; 16])?;
        let addr_msgs = sock.dump(RTM_GETADDR, &[0u8; 8])?;
        let route_msgs = sock.dump(RTM_GETROUTE, &[0u8; 12])?;

        let (wifi_names, freq_by_name) = match self.wifi_conn() {
            Ok(_) => match self.nl80211_interfaces() {
                Ok(ifaces) => {
                    let mut names = std::collections::HashMap::new();
                    let mut freqs = std::collections::HashMap::new();
                    for (n, f) in ifaces {
                        freqs.insert(n.clone(), f);
                        names.insert(n, true);
                    }
                    (names, freqs)
                }
                Err(_) => (HashMap::new(), HashMap::new()),
            },
            Err(_) => (HashMap::new(), HashMap::new()),
        };

        let mut devices: Vec<Device> = Vec::new();
        let mut by_index: HashMap<i32, usize> = HashMap::new();
        for msg in &link_msgs {
            if msg.payload.len() < 16 {
                continue;
            }
            // ifinfomsg: family u8, pad u8, type u16, index i32, flags u32, change u32
            let ifi_type = u16::from_ne_bytes([msg.payload[2], msg.payload[3]]) as u32;
            let index = i32::from_ne_bytes([
                msg.payload[4],
                msg.payload[5],
                msg.payload[6],
                msg.payload[7],
            ]);
            let flags = u32::from_ne_bytes([
                msg.payload[8],
                msg.payload[9],
                msg.payload[10],
                msg.payload[11],
            ]);
            let attrs = parse_attrs(&msg.payload[16..]);
            let name = attr_str(&attrs, 3).unwrap_or_default();
            let mac_bytes = attrs
                .iter()
                .find(|(t, _)| *t == 1)
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            let mtu = attr_u32(&attrs, 4).unwrap_or(0) as i32;
            let oper = attr_u8(&attrs, 16).unwrap_or(0);
            let kind_str = attrs.iter().find(|(t, _)| *t == 18).and_then(|(_, v)| {
                let nested = parse_attrs(v);
                attr_str(&nested, 1)
            });
            let link_type = match kind_str {
                Some(k) => k.to_lowercase(),
                None => match ifi_type {
                    742 => "sit".to_string(),
                    _ => "device".to_string(),
                },
            };
            let is_loopback = flags & 0x8 != 0;
            let up = flags & 0x1 != 0;
            let oper_name = oper_state_name(oper);
            let carrier = (flags & 0x8) != 0 || oper_name == "up" || oper_name == "unknown";
            let is_wifi = wifi_names.contains_key(&name);
            let kind = infer_kind(&name, &link_type, is_loopback, is_wifi);
            let mut d = Device {
                id: name.clone(),
                index,
                name: name.clone(),
                kind,
                link_type: link_type.clone(),
                up,
                carrier,
                mac: format_mac(&mac_bytes),
                mtu,
                state: oper_name.to_string(),
                ..Default::default()
            };
            if is_wifi {
                d.frequency = freq_by_name.get(&name).copied().unwrap_or(0);
            }
            by_index.insert(index, devices.len());
            devices.push(d);
        }

        for msg in &addr_msgs {
            if msg.payload.len() < 8 {
                continue;
            }
            let prefixlen = msg.payload[1];
            let index = i32::from_ne_bytes([
                msg.payload[4],
                msg.payload[5],
                msg.payload[6],
                msg.payload[7],
            ]);
            let attrs = parse_attrs(&msg.payload[8..]);
            let address_bytes = attrs.iter().find(|(t, _)| *t == 1).map(|(_, v)| v.clone());
            let local_bytes = attrs.iter().find(|(t, _)| *t == 2).map(|(_, v)| v.clone());
            let addr_bytes = local_bytes.clone().or_else(|| address_bytes.clone());
            let Some(addr_bytes) = addr_bytes else {
                continue;
            };
            if addr_bytes.is_empty() {
                continue;
            }
            let effective_prefixlen = match (&local_bytes, &address_bytes) {
                (Some(local), Some(address)) if local != address => {
                    if local.len() == 16 {
                        128
                    } else {
                        32
                    }
                }
                _ => prefixlen,
            };
            if let Some(&idx) = by_index.get(&index) {
                let s = format!("{}/{}", ip_string(&addr_bytes), effective_prefixlen);
                devices[idx].addresses.get_or_insert_with(Vec::new).push(s);
            }
        }

        let mut routes: Vec<Route> = Vec::new();
        for msg in &route_msgs {
            if msg.payload.len() < 12 {
                continue;
            }
            let dst_len = msg.payload[1];
            let table = msg.payload[4];
            let flags = u32::from_ne_bytes([
                msg.payload[8],
                msg.payload[9],
                msg.payload[10],
                msg.payload[11],
            ]);
            if flags & 0x0200 != 0 {
                continue;
            }
            let attrs = parse_attrs(&msg.payload[12..]);
            let effective_table = if table != 0 {
                table as u32
            } else {
                attr_u32(&attrs, 15).unwrap_or(254)
            };
            if effective_table != 254 {
                continue;
            }
            let dst_bytes = attrs.iter().find(|(t, _)| *t == 1).map(|(_, v)| v.clone());
            let dest = match &dst_bytes {
                None => "default".to_string(),
                Some(b) => format!("{}/{}", ip_string(b), dst_len),
            };
            let gw = attrs
                .iter()
                .find(|(t, _)| *t == 5)
                .map(|(_, v)| ip_string(v))
                .unwrap_or_default();
            let metric = attr_u32(&attrs, 6).unwrap_or(0);
            if let Some((_, mp)) = attrs.iter().find(|(t, _)| *t == 9) {
                let _nexthops = parse_nexthops(mp);
                routes.push(Route {
                    destination: dest,
                    gateway: String::new(),
                    device: String::new(),
                    metric,
                });
                continue;
            }
            let oif = attr_u32(&attrs, 4).unwrap_or(0) as i32;
            let dev_name = by_index
                .get(&oif)
                .map(|&i| devices[i].name.clone())
                .unwrap_or_default();
            routes.push(Route {
                destination: dest,
                gateway: gw,
                device: dev_name,
                metric,
            });
        }
        routes.sort_by(
            |a, b| match (a.destination == "default", b.destination == "default") {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Equal,
            },
        );
        Ok((devices, routes))
    }

    fn nl80211_interfaces(&self) -> Result<Vec<(String, i32)>, String> {
        let mut nl = Nl80211::open()?;
        nl.interfaces()
    }

    pub fn cached_access_points(&self, device: &str) -> Result<Vec<AccessPoint>, String> {
        let mut nl = match self.wifi_conn() {
            Ok(_) => Nl80211::open().map_err(|e| format!("{ERR_UNAVAILABLE}: nl80211: {e}"))?,
            Err(e) => {
                return Err(format!("{ERR_UNAVAILABLE}: nl80211: {e}"));
            }
        };
        let ifaces = nl.interfaces()?;
        let mut out: Vec<AccessPoint> = Vec::new();
        for (name, _freq) in ifaces {
            if !device.is_empty() && name != device {
                continue;
            }
            if let Ok(aps) = nl.scan_results(&name) {
                out.extend(aps);
            }
        }
        out.sort_by(|a, b| b.signal.cmp(&a.signal));
        Ok(out)
    }

    pub fn scan_access_points(&self, device: &str) -> Result<(), String> {
        let mut nl = match self.wifi_conn() {
            Ok(_) => Nl80211::open().map_err(|e| format!("{ERR_UNAVAILABLE}: nl80211: {e}"))?,
            Err(e) => {
                return Err(format!("{ERR_UNAVAILABLE}: nl80211: {e}"));
            }
        };
        let ifaces = nl.interfaces()?;
        for (name, _) in &ifaces {
            if !device.is_empty() && name != device {
                continue;
            }
            nl.trigger_scan(name)
                .map_err(|e| format!("{ERR_PERMISSION}: nl80211 scan: {e}"))?;
            return Ok(());
        }
        Err(format!("{ERR_NOT_FOUND}: wifi interface {device:?}"))
    }

    pub fn close(&self) {}
}

#[allow(dead_code)]
struct Nexthop {
    ifindex: i32,
    gateway: String,
}

fn parse_nexthops(mp: &[u8]) -> Vec<Nexthop> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + 8 <= mp.len() {
        let len = u16::from_ne_bytes([mp[off], mp[off + 1]]) as usize;
        if len < 8 || off + len > mp.len() {
            break;
        }
        let ifindex = i32::from_ne_bytes([mp[off + 4], mp[off + 5], mp[off + 6], mp[off + 7]]);
        let attrs = parse_attrs(&mp[off + 8..off + len]);
        let gateway = attrs
            .iter()
            .find(|(t, _)| *t == 1) // RTA_GATEWAY inside nexthop
            .map(|(_, v)| ip_string(v))
            .unwrap_or_default();
        out.push(Nexthop { ifindex, gateway });
        off += align4(len);
    }
    out
}

pub fn dbm_to_percent(dbm: i32) -> i32 {
    let p = 2 * (dbm + 100);
    if p < 0 {
        0
    } else if p > 100 {
        100
    } else {
        p
    }
}

// ---------------------------------------------------------------------
// nl80211 over generic netlink.

const NL80211_CMD_GET_INTERFACE: u8 = 5;
const NL80211_CMD_TRIGGER_SCAN: u8 = 33;
const NL80211_CMD_GET_SCAN: u8 = 32;
const NL80211_ATTR_IFINDEX: u16 = 3;
const NL80211_ATTR_IFNAME: u16 = 4;
const NL80211_ATTR_WIPHY_FREQ: u16 = 27;
const NL80211_ATTR_SCAN_SSIDS: u16 = 45;
const NL80211_ATTR_BSS: u16 = 47;
const NL80211_BSS_BSSID: u16 = 1;
const NL80211_BSS_FREQUENCY: u16 = 2;
const NL80211_BSS_INFORMATION_ELEMENTS: u16 = 6;
const NL80211_BSS_SIGNAL_MBM: u16 = 7;

struct Nl80211 {
    sock: NlSocket,
    family_id: u16,
}

impl Nl80211 {
    fn open() -> Result<Self, String> {
        let mut sock = NlSocket::new(16)?;
        // Resolve nl80211 family id via CTRL_CMD_GETFAMILY (3).
        let mut payload = vec![3u8, 1u8, 0u8, 0u8]; // genl cmd=GETFAMILY version=1
        payload.extend_from_slice(&nl_attr(2, b"nl80211\0"));
        let msgs = sock.request(16, 0, &payload)?;
        let mut family_id = 0u16;
        for m in &msgs {
            if m.payload.len() >= 4 {
                for (t, v) in parse_attrs(&m.payload[4..]) {
                    if t == 1 && v.len() >= 2 {
                        family_id = u16::from_ne_bytes([v[0], v[1]]);
                    }
                }
            }
        }
        if family_id == 0 {
            return Err("nl80211 family not found".to_string());
        }
        Ok(Self { sock, family_id })
    }

    fn genl_dump(&mut self, cmd: u8, attrs: &[u8]) -> Result<Vec<NlMessage>, String> {
        let mut payload = vec![cmd, 1u8, 0u8, 0u8];
        payload.extend_from_slice(attrs);
        self.sock.dump(self.family_id, &payload)
    }

    fn genl_request(&mut self, cmd: u8, attrs: &[u8]) -> Result<Vec<NlMessage>, String> {
        let mut payload = vec![cmd, 1u8, 0u8, 0u8];
        payload.extend_from_slice(attrs);
        self.sock.request(self.family_id, 0, &payload)
    }

    pub fn interfaces(&mut self) -> Result<Vec<(String, i32)>, String> {
        let msgs = self.genl_dump(NL80211_CMD_GET_INTERFACE, &[])?;
        let mut out = Vec::new();
        for m in &msgs {
            if m.payload.len() < 4 {
                continue;
            }
            let attrs = parse_attrs(&m.payload[4..]);
            let Some(name) = attr_str(&attrs, NL80211_ATTR_IFNAME) else {
                continue;
            };
            let frequency = attr_u32(&attrs, NL80211_ATTR_WIPHY_FREQ).unwrap_or(0) as i32;
            out.push((name, frequency));
        }
        Ok(out)
    }

    fn ifindex_by_name(&mut self, name: &str) -> Result<u32, String> {
        let msgs = self.genl_dump(NL80211_CMD_GET_INTERFACE, &[])?;
        for m in &msgs {
            if m.payload.len() < 4 {
                continue;
            }
            let attrs = parse_attrs(&m.payload[4..]);
            if attr_str(&attrs, NL80211_ATTR_IFNAME).as_deref() == Some(name) {
                return attr_u32(&attrs, NL80211_ATTR_IFINDEX)
                    .ok_or_else(|| "missing ifindex".to_string());
            }
        }
        Err(format!("{ERR_NOT_FOUND}: wifi interface {name:?}"))
    }

    pub fn trigger_scan(&mut self, name: &str) -> Result<(), String> {
        let ifindex = self.ifindex_by_name(name)?;
        let mut attrs = nl_attr_u32(NL80211_ATTR_IFINDEX, ifindex);
        // NL80211_ATTR_SCAN_SSIDS empty nested (wildcard).
        attrs.extend_from_slice(&nl_attr(NL80211_ATTR_SCAN_SSIDS, &[]));
        self.genl_request(NL80211_CMD_TRIGGER_SCAN, &attrs)?;
        Ok(())
    }

    pub fn scan_results(&mut self, name: &str) -> Result<Vec<AccessPoint>, String> {
        let ifindex = self.ifindex_by_name(name)?;
        let attrs = nl_attr_u32(NL80211_ATTR_IFINDEX, ifindex);
        let msgs = self.genl_dump(NL80211_CMD_GET_SCAN, &attrs)?;
        let mut out = Vec::new();
        for m in &msgs {
            if m.payload.len() < 4 {
                continue;
            }
            let top = parse_attrs(&m.payload[4..]);
            let Some((_, bss)) = top.iter().find(|(t, _)| *t == NL80211_ATTR_BSS) else {
                continue;
            };
            let bss_attrs = parse_attrs(bss);
            let bssid = bss_attrs
                .iter()
                .find(|(t, _)| *t == NL80211_BSS_BSSID)
                .map(|(_, v)| format_mac(v))
                .unwrap_or_default();
            let frequency = attr_u32(&bss_attrs, NL80211_BSS_FREQUENCY).unwrap_or(0) as i32;
            let signal_mbm = bss_attrs
                .iter()
                .find(|(t, _)| *t == NL80211_BSS_SIGNAL_MBM)
                .and_then(|(_, v)| {
                    if v.len() >= 4 {
                        Some(i32::from_ne_bytes([v[0], v[1], v[2], v[3]]))
                    } else {
                        None
                    }
                });
            let ies = bss_attrs
                .iter()
                .find(|(t, _)| *t == NL80211_BSS_INFORMATION_ELEMENTS)
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            let ssid = parse_ie_ssid(&ies);
            let (signal, signal_dbm) = match signal_mbm {
                Some(mbm) => {
                    let dbm = mbm / 100;
                    (dbm_to_percent(dbm), Some(dbm))
                }
                None => (0, None),
            };
            out.push(AccessPoint {
                device: name.to_string(),
                ssid,
                bssid,
                signal,
                signal_dbm,
                frequency,
                security: "unknown".to_string(),
                ..Default::default()
            });
        }
        Ok(out)
    }
}

fn parse_ie_ssid(ies: &[u8]) -> String {
    let mut off = 0usize;
    while off + 2 <= ies.len() {
        let id = ies[off];
        let len = ies[off + 1] as usize;
        if off + 2 + len > ies.len() {
            break;
        }
        if id == 0 {
            return String::from_utf8_lossy(&ies[off + 2..off + 2 + len]).into_owned();
        }
        off += 2 + len;
    }
    String::new()
}

fn nl_attr(typ: u16, payload: &[u8]) -> Vec<u8> {
    let len = 4 + payload.len();
    let mut out = Vec::with_capacity(align4(len));
    out.extend_from_slice(&(len as u16).to_ne_bytes());
    out.extend_from_slice(&typ.to_ne_bytes());
    out.extend_from_slice(payload);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

fn nl_attr_u32(typ: u16, v: u32) -> Vec<u8> {
    nl_attr(typ, &v.to_ne_bytes())
}

/// Watch socket for rtnetlink link/address notifications.
pub fn watch_socket() -> Result<std::os::fd::OwnedFd, String> {
    let fd = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_RAW, 0) };
    if fd < 0 {
        return Err(go_errno(&io::Error::last_os_error()));
    }
    let owned = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
    let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    addr.nl_family = libc::AF_NETLINK as u16;
    addr.nl_groups = 0x3F; // RTNLGRP_LINK(1) | IPV4_IFADDR|IPV6_IFADDR bits via groups mask is set per-group below
    // Bind first (kernel assigns port id), then join groups.
    let rc = unsafe {
        libc::bind(
            fd,
            (&addr as *const libc::sockaddr_nl) as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_nl>() as u32,
        )
    };
    if rc != 0 {
        return Err(go_errno(&io::Error::last_os_error()));
    }
    for group in [1u32, 5, 9] {
        let rc = unsafe {
            libc::setsockopt(
                fd,
                270,
                1,
                &group as *const u32 as *const libc::c_void,
                std::mem::size_of::<u32>() as u32,
            )
        };
        if rc != 0 {
            return Err(go_errno(&io::Error::last_os_error()));
        }
    }
    Ok(owned)
}

pub fn parse_watch_messages(buf: &[u8]) -> Vec<(u16, String)> {
    let mut out = Vec::new();
    for msg in parse_messages(buf) {
        match msg.msg_type {
            RTM_NEWLINK | RTM_DELLINK => {
                let name = if msg.payload.len() >= 16 {
                    let attrs = parse_attrs(&msg.payload[16..]);
                    attr_str(&attrs, 3).unwrap_or_default()
                } else {
                    String::new()
                };
                out.push((RTM_NEWLINK, name));
            }
            RTM_NEWADDR | RTM_DELADDR => {
                out.push((RTM_NEWADDR, String::new()));
            }
            _ => {}
        }
    }
    out
}

impl std::os::fd::FromRawFd for NlSocket {
    unsafe fn from_raw_fd(fd: i32) -> Self {
        Self { fd, seq: 0 }
    }
}

impl AsRawFd for NlSocket {
    fn as_raw_fd(&self) -> i32 {
        self.fd
    }
}
