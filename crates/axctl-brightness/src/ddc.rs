use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::{Backend, Device, KIND_DDC, clamp01};
use crate::fallback::{ToolRunner, fallback_apply_ddc, fallback_enumerate_ddc, fallback_read_ddc};

const I2C_SLAVE_ADDRESS_DDC: i64 = 0x37;
const I2C_SLAVE_ADDRESS_EDID: i64 = 0x50;
const IOCTL_I2C_SLAVE: libc::c_ulong = 0x0703;
const IOCTL_I2C_TIMEOUT: libc::c_ulong = 0x0702;
const VCP_BRIGHTNESS: u8 = 0x10;
const OPCODE_GET_VCP: u8 = 0x01;
const OPCODE_SET_VCP: u8 = 0x03;
const OPCODE_VCP_REPLY: u8 = 0x02;
const HOST_ADDRESS_BYTE: u8 = 0x51;
const DDC_WRITE_ADDRESS: u8 = 0x6e;
const DDC_GET_ATTEMPTS: usize = 3;
const DDC_PROBE_ATTEMPTS: usize = 1;
const DDC_PROBE_TIMEOUT: Duration = Duration::from_millis(350);

/// One open I2C bus speaking to one slave at a time.
pub trait I2cTransport: Send {
    fn set_slave(&mut self, addr: i64) -> Result<(), String>;
    fn write(&mut self, data: &[u8]) -> Result<(), String>;
    fn read(&mut self, data: &mut [u8]) -> Result<(), String>;
    fn close(&mut self) -> Result<(), String> {
        Ok(())
    }
}

pub struct FileTransport {
    file: File,
}

fn ioctl_set_int(fd: i32, request: libc::c_ulong, value: i64) -> Result<(), String> {
    let rc = unsafe { libc::ioctl(fd, request, value as libc::c_ulong) };
    if rc != 0 {
        return Err(io::Error::last_os_error().to_string());
    }
    Ok(())
}

impl I2cTransport for FileTransport {
    fn set_slave(&mut self, addr: i64) -> Result<(), String> {
        ioctl_set_int(self.file.as_raw_fd(), IOCTL_I2C_SLAVE, addr)
    }

    fn write(&mut self, data: &[u8]) -> Result<(), String> {
        self.file.write_all(data).map_err(|e| e.to_string())
    }

    fn read(&mut self, data: &mut [u8]) -> Result<(), String> {
        let mut got = 0;
        while got < data.len() {
            match self.file.read(&mut data[got..]) {
                Ok(0) => {
                    return Err(format!("short i2c read: {got} of {} bytes", data.len()));
                }
                Ok(n) => got += n,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err.to_string()),
            }
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), String> {
        Ok(())
    }
}

pub(crate) fn open_i2c_bus(path: &Path) -> Result<Box<dyn I2cTransport>, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    // Bound each bus transaction so a wedged monitor cannot block the
    // daemon forever; the retry layer handles ordinary timeouts.
    let _ = ioctl_set_int(file.as_raw_fd(), IOCTL_I2C_TIMEOUT, 100);
    Ok(Box::new(FileTransport { file }))
}

#[derive(Clone, Copy)]
#[allow(dead_code)]
struct CacheEntry {
    value: f64,
    at: Instant,
}

#[derive(Default)]
struct DdcState {
    max_by_bus: HashMap<String, u16>,
    value_by_bus: HashMap<String, CacheEntry>,
    last_tx: HashMap<String, Instant>,
}

pub type OpenBusFn = Arc<dyn Fn(&Path) -> Result<Box<dyn I2cTransport>, String> + Send + Sync>;

pub struct DdcClient {
    dir: PathBuf,
    drm_root: PathBuf,
    attempts: usize,
    wait_get: Duration,
    wait_set: Duration,
    probe_timeout: Duration,
    sleep: Arc<dyn Fn(Duration) + Send + Sync>,
    now: Arc<dyn Fn() -> Instant + Send + Sync>,
    open_bus: OpenBusFn,
    state: Mutex<DdcState>,
}

impl DdcClient {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            drm_root: PathBuf::from("/sys/class/drm"),
            attempts: DDC_GET_ATTEMPTS,
            wait_get: Duration::from_millis(40),
            wait_set: Duration::from_millis(50),
            probe_timeout: DDC_PROBE_TIMEOUT,
            sleep: Arc::new(|d| thread::sleep(d)),
            now: Arc::new(Instant::now),
            open_bus: Arc::new(open_i2c_bus),
            state: Mutex::new(DdcState::default()),
        }
    }

    pub fn with_drm_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.drm_root = root.into();
        self
    }

    fn pace(&self, bus: &str, gap: Duration) {
        if gap.is_zero() {
            return;
        }
        let last = self.state.lock().unwrap().last_tx.get(bus).copied();
        let Some(last) = last else {
            return;
        };
        let remaining = gap.checked_sub((self.now)().duration_since(last));
        if let Some(remaining) = remaining {
            if !remaining.is_zero() {
                (self.sleep)(remaining);
            }
        }
    }

    fn record_tx(&self, bus: &str) {
        let now = (self.now)();
        self.state
            .lock()
            .unwrap()
            .last_tx
            .insert(bus.to_string(), now);
    }

    fn remember(&self, bus: &str, reply: &VcpReply) {
        if reply.max == 0 {
            return;
        }
        let mut state = self.state.lock().unwrap();
        state.max_by_bus.insert(bus.to_string(), reply.max);
        state.value_by_bus.insert(
            bus.to_string(),
            CacheEntry {
                value: reply.current as f64 / reply.max as f64,
                at: (self.now)(),
            },
        );
    }

    fn cached_max(&self, bus: &str) -> Option<u16> {
        self.state.lock().unwrap().max_by_bus.get(bus).copied()
    }

    fn get_vcp(
        &self,
        transport: &mut dyn I2cTransport,
        bus: &str,
        vcp: u8,
        attempts: usize,
    ) -> Result<VcpReply, String> {
        let mut last_err: Option<String> = None;
        for attempt in 0..attempts {
            if attempt > 0 {
                (self.sleep)(Duration::from_millis(50 * attempt as u64));
            }
            self.pace(bus, self.wait_set);
            if let Err(err) = transport.set_slave(I2C_SLAVE_ADDRESS_DDC) {
                last_err = Some(err);
                continue;
            }
            if let Err(err) = transport.write(&build_get_vcp_frame(vcp)) {
                last_err = Some(err);
                continue;
            }
            self.record_tx(bus);
            (self.sleep)(self.wait_get);
            for _read_attempt in 0..3 {
                let mut buf = [0u8; 11];
                if let Err(err) = transport.read(&mut buf) {
                    last_err = Some(err);
                    break;
                }
                let reply = match parse_vcp_reply(&buf) {
                    Ok(reply) => reply,
                    Err(err) => {
                        last_err = Some(err);
                        continue;
                    }
                };
                if reply.result_code != 0 {
                    return Err(format!(
                        "monitor reports VCP 0x{vcp:02x} unsupported (result {})",
                        reply.result_code
                    ));
                }
                if reply.vcp != vcp {
                    last_err = Some(format!(
                        "VCP reply for 0x{:02x} does not match request 0x{vcp:02x}",
                        reply.vcp
                    ));
                    continue;
                }
                self.record_tx(bus);
                return Ok(reply);
            }
        }
        Err(last_err.unwrap_or_else(|| "no DDC reply".to_string()))
    }

    fn set_vcp(
        &self,
        transport: &mut dyn I2cTransport,
        bus: &str,
        vcp: u8,
        value: u16,
        attempts: usize,
    ) -> Result<(), String> {
        let mut last_err: Option<String> = None;
        for attempt in 0..attempts {
            if attempt > 0 {
                (self.sleep)(Duration::from_millis(50 * attempt as u64));
            }
            self.pace(bus, self.wait_set);
            if let Err(err) = transport.set_slave(I2C_SLAVE_ADDRESS_DDC) {
                last_err = Some(err);
                continue;
            }
            if let Err(err) = transport.write(&build_set_vcp_frame(vcp, value)) {
                last_err = Some(err);
                continue;
            }
            self.record_tx(bus);
            return Ok(());
        }
        Err(last_err.unwrap_or_else(|| "no DDC reply".to_string()))
    }

    fn bus_numbers(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut buses: Vec<String> = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(num) = name.strip_prefix("i2c-") else {
                continue;
            };
            if num.parse::<i64>().is_ok() {
                buses.push(num.to_string());
            }
        }
        buses.sort_by_key(|b| b.parse::<i64>().unwrap_or(0));
        buses
    }

    fn drm_buses(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.drm_root) else {
            return Vec::new();
        };
        let mut seen = std::collections::HashSet::new();
        let mut buses: Vec<String> = Vec::new();
        for entry in entries.flatten() {
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_dir || !name.starts_with("card") || !name.contains('-') {
                continue;
            }
            let link = entry.path().join("ddc");
            let Ok(target) = std::fs::read_link(&link) else {
                continue;
            };
            let base = target
                .to_string_lossy()
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_string();
            let Some(num) = base.strip_prefix("i2c-") else {
                continue;
            };
            if num.parse::<i64>().is_err() || !seen.insert(num.to_string()) {
                continue;
            }
            buses.push(num.to_string());
        }
        buses.sort_by_key(|b| b.parse::<i64>().unwrap_or(0));
        buses
    }

    fn probe_bus(&self, bus: &str) -> Option<Device> {
        let path = self.dir.join(format!("i2c-{bus}"));
        let mut transport = (self.open_bus)(&path).ok()?;
        let (edid, has_edid) = read_edid(&mut *transport);
        let vcp_result = self.get_vcp(&mut *transport, bus, VCP_BRIGHTNESS, DDC_PROBE_ATTEMPTS);
        if !has_edid && vcp_result.is_err() {
            return None;
        }
        let mut device = Device {
            name: format!("ddc-{bus}"),
            key: format!("ddc-{bus}"),
            kind: KIND_DDC.to_string(),
            bus: bus.to_string(),
            ..Default::default()
        };
        if has_edid {
            device.model = edid_model(&edid);
        }
        if let Ok(reply) = &vcp_result {
            if reply.max > 0 {
                self.remember(bus, reply);
                device.brightness = Some(reply.current as f64 / reply.max as f64);
            }
        }
        let _ = transport.close();
        Some(device)
    }

    fn probe_all(self: &Arc<Self>, buses: &[String]) -> Vec<Device> {
        if buses.is_empty() {
            return Vec::new();
        }
        let (sender, receiver) = mpsc::channel::<(usize, Option<Device>)>();
        for (idx, bus) in buses.iter().enumerate() {
            let sender = sender.clone();
            let client = self.clone();
            let bus = bus.clone();
            thread::spawn(move || {
                let found = client.probe_bus(&bus);
                let _ = sender.send((idx, found));
            });
        }
        drop(sender);
        let mut results: Vec<Option<Device>> = vec![None; buses.len()];
        let deadline = Instant::now() + self.probe_timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match receiver.recv_timeout(remaining) {
                Ok((idx, device)) => {
                    results[idx] = device;
                    if results.iter().all(Option::is_some) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        results.into_iter().flatten().collect()
    }

    pub(crate) fn enumerate_shared(self: &Arc<Self>) -> Result<Vec<Device>, String> {
        let drm = self.drm_buses();
        if !drm.is_empty() {
            let out = self.probe_all(&drm);
            if !out.is_empty() {
                return Ok(out);
            }
            let probed: std::collections::HashSet<&str> = drm.iter().map(String::as_str).collect();
            let rest: Vec<String> = self
                .bus_numbers()
                .into_iter()
                .filter(|b| !probed.contains(b.as_str()))
                .collect();
            return Ok(self.probe_all(&rest));
        }
        Ok(self.probe_all(&self.bus_numbers()))
    }

    pub(crate) fn get(&self, bus: &str) -> Result<f64, String> {
        let path = self.dir.join(format!("i2c-{bus}"));
        let mut transport = (self.open_bus)(&path)?;
        let reply = self.get_vcp(&mut *transport, bus, VCP_BRIGHTNESS, self.attempts)?;
        let _ = transport.close();
        if reply.max == 0 {
            return Err(format!(
                "monitor on bus {bus} reports invalid VCP maximum 0"
            ));
        }
        self.remember(bus, &reply);
        Ok(clamp01(reply.current as f64 / reply.max as f64))
    }

    pub(crate) fn set(&self, bus: &str, value: f64) -> Result<(), String> {
        let mut max = self.cached_max(bus);
        let path = self.dir.join(format!("i2c-{bus}"));
        let mut transport = (self.open_bus)(&path)?;
        if max.is_none() {
            if let Ok(reply) = self.get_vcp(&mut *transport, bus, VCP_BRIGHTNESS, self.attempts) {
                if reply.max > 0 {
                    self.remember(bus, &reply);
                    max = Some(reply.max);
                }
            }
        }
        let max = max.filter(|m| *m > 0).unwrap_or(100);
        let raw = (clamp01(value) * max as f64 + 0.5) as u16;
        let result = self.set_vcp(&mut *transport, bus, VCP_BRIGHTNESS, raw, self.attempts);
        let _ = transport.close();
        result?;
        self.state.lock().unwrap().value_by_bus.insert(
            bus.to_string(),
            CacheEntry {
                value: clamp01(value),
                at: (self.now)(),
            },
        );
        Ok(())
    }
}

fn ddc_checksum_frame(payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(payload.len() + 3);
    frame.push(HOST_ADDRESS_BYTE);
    frame.push((payload.len() as u8) | 0x80);
    frame.extend_from_slice(payload);
    let mut sum: u8 = DDC_WRITE_ADDRESS;
    for byte in &frame {
        sum ^= *byte;
    }
    frame.push(sum);
    frame
}

pub(crate) fn build_get_vcp_frame(vcp: u8) -> Vec<u8> {
    ddc_checksum_frame(&[OPCODE_GET_VCP, vcp])
}

pub(crate) fn build_set_vcp_frame(vcp: u8, value: u16) -> Vec<u8> {
    ddc_checksum_frame(&[OPCODE_SET_VCP, vcp, (value >> 8) as u8, value as u8])
}

#[derive(Debug, Clone, Copy, Default)]
#[allow(dead_code)]
pub(crate) struct VcpReply {
    pub(crate) result_code: u8,
    pub(crate) vcp: u8,
    pub(crate) typ: u8,
    pub(crate) max: u16,
    pub(crate) current: u16,
}

pub(crate) fn parse_vcp_reply(data: &[u8]) -> Result<VcpReply, String> {
    if data.len() < 11 {
        return Err(format!("short DDC reply: {} bytes", data.len()));
    }
    if data[0] != 0x6e {
        return Err(format!(
            "unexpected DDC reply source byte 0x{:02x}",
            data[0]
        ));
    }
    let mut sum: u8 = 0;
    for byte in &data[..11] {
        sum ^= *byte;
    }
    if sum != 0x50 {
        return Err("bad DDC reply checksum".to_string());
    }
    if data[2] != OPCODE_VCP_REPLY {
        return Err(format!("unexpected DDC reply opcode 0x{:02x}", data[2]));
    }
    Ok(VcpReply {
        result_code: data[3],
        vcp: data[4],
        typ: data[5],
        max: u16::from_be_bytes([data[6], data[7]]),
        current: u16::from_be_bytes([data[8], data[9]]),
    })
}

pub(crate) fn read_edid(transport: &mut dyn I2cTransport) -> (Vec<u8>, bool) {
    if transport.set_slave(I2C_SLAVE_ADDRESS_EDID).is_err() {
        return (Vec::new(), false);
    }
    if transport.write(&[0x00]).is_err() {
        return (Vec::new(), false);
    }
    let mut data = vec![0u8; 128];
    if transport.read(&mut data).is_err() {
        return (Vec::new(), false);
    }
    if !valid_edid_block(&data) {
        return (Vec::new(), false);
    }
    (data, true)
}

pub(crate) fn valid_edid_block(data: &[u8]) -> bool {
    if data.len() < 128 {
        return false;
    }
    let header: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
    if data[..8] != header {
        return false;
    }
    let sum: u8 = data[..128].iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
    sum == 0
}

pub(crate) fn edid_model(data: &[u8]) -> String {
    if data.len() < 18 {
        return String::new();
    }
    let manufacturer = u16::from_be_bytes([data[8], data[9]]);
    let letters: Vec<u8> = [
        b'A' + ((manufacturer >> 10) & 0x1f) as u8 - 1,
        b'A' + ((manufacturer >> 5) & 0x1f) as u8 - 1,
        b'A' + (manufacturer & 0x1f) as u8 - 1,
    ]
    .to_vec();
    if letters.iter().any(|l| !(b'A'..=b'Z').contains(l)) {
        return String::new();
    }
    let product = u16::from_le_bytes([data[10], data[11]]);
    format!("{}:{product:04X}", String::from_utf8_lossy(&letters))
}

/// Backend wrapper owning the client behind the `Backend` trait.
pub struct DdcBackend {
    client: Arc<DdcClient>,
    runner: Arc<dyn ToolRunner>,
}

impl DdcBackend {
    pub fn new(client: Arc<DdcClient>) -> Self {
        Self::with_runner(client, Arc::new(crate::fallback::SystemToolRunner))
    }

    pub fn with_runner(client: Arc<DdcClient>, runner: Arc<dyn ToolRunner>) -> Self {
        Self { client, runner }
    }

    fn permission_hint(&self, device: &Device, err: &io::Error) -> String {
        let path = self.client.dir.join(format!("i2c-{}", device.bus));
        format!(
            "opening {}: {err} (the daemon user needs the i2c group for /dev/i2c-*)",
            path.display()
        )
    }
}

impl Backend for DdcBackend {
    fn kind(&self) -> &'static str {
        KIND_DDC
    }

    fn enumerate(&self) -> Result<Vec<Device>, String> {
        let devices = self.client.enumerate_shared()?;
        if !devices.is_empty() {
            return Ok(devices);
        }
        if self.runner.available("ddcutil") {
            if let Ok(fallback) = fallback_enumerate_ddc(&*self.runner) {
                if !fallback.is_empty() {
                    return Ok(fallback);
                }
            }
        }
        Ok(devices)
    }

    fn read(&self, device: &Device) -> Result<f64, String> {
        match self.client.get(&device.bus) {
            Ok(value) => Ok(value),
            Err(err) => {
                if let Ok(value) = fallback_read_ddc(&*self.runner, &device.bus) {
                    return Ok(value);
                }
                if err.contains("Permission denied") {
                    return Err(self.permission_hint(device, &io::Error::from_raw_os_error(13)));
                }
                Err(err)
            }
        }
    }

    fn apply(&self, device: &Device, value: f64) -> Result<(), String> {
        match self.client.set(&device.bus, value) {
            Ok(()) => Ok(()),
            Err(err) => {
                let pct = (clamp01(value) * 100.0 + 0.5) as i64;
                if fallback_apply_ddc(&*self.runner, &device.bus, pct).is_ok() {
                    return Ok(());
                }
                if err.contains("Permission denied") {
                    return Err(self.permission_hint(device, &io::Error::from_raw_os_error(13)));
                }
                Err(err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_reply_parsing() {
        let get = build_get_vcp_frame(0x10);
        assert_eq!(&get[..4], &[0x51, 0x82, 0x01, 0x10]);
        let set = build_set_vcp_frame(0x10, 75);
        assert_eq!(&set[..6], &[0x51, 0x84, 0x03, 0x10, 0x00, 75]);

        // Build a valid reply: source 0x6e, len, opcode 2, result 0, vcp,
        // type, max=100, current=75, checksum so XOR of first 11 = 0x50.
        let mut reply = vec![
            0x6eu8, 0x88, 0x02, 0x00, 0x10, 0x01, 0x00, 100, 0x00, 75, 0x00,
        ];
        let mut sum: u8 = 0;
        for b in reply.iter().take(10) {
            sum ^= *b;
        }
        reply[10] = sum ^ 0x50;
        let parsed = parse_vcp_reply(&reply).unwrap();
        assert_eq!(parsed.max, 100);
        assert_eq!(parsed.current, 75);
        reply[10] ^= 0xff;
        assert!(parse_vcp_reply(&reply).is_err());
    }

    #[test]
    fn edid_validation_and_model() {
        let mut block = vec![0u8; 128];
        block[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        // "DEL" manufacturer = 0x10AC? Compute: D=4,E=5,L=12 -> bits.
        let manufacturer: u16 = (4 << 10) | (5 << 5) | 12;
        block[8] = (manufacturer >> 8) as u8;
        block[9] = (manufacturer & 0xff) as u8;
        block[10] = 0x34;
        block[11] = 0x12;
        let sum: u8 = block.iter().fold(0u8, |a, b| a.wrapping_add(*b));
        block[127] = 0u8.wrapping_sub(sum);
        assert!(valid_edid_block(&block));
        assert_eq!(edid_model(&block), "DEL:1234");
    }
}
