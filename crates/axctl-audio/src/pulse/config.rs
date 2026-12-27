//! Server discovery, client.conf parsing and cookie loading,
//! mirroring Go `pulse/config.go` (+ unix helpers).

use std::path::{Path, PathBuf};

const COOKIE_SIZE: usize = 256;
const DEFAULT_PORT: &str = "4713";

#[derive(Debug, Clone, Default)]
pub struct ClientConf {
    pub default_server: String,
    pub default_sink: String,
    pub default_source: String,
    pub cookie_file: String,
}

#[derive(Debug, Clone)]
pub struct Address {
    pub network: String,
    pub addr: String,
}

fn home_dir() -> String {
    if let Ok(h) = std::env::var("HOME") {
        if !h.is_empty() {
            return h;
        }
    }
    String::new()
}

fn config_file() -> String {
    if let Ok(f) = std::env::var("PULSE_CLIENTCONFIG") {
        if !f.is_empty() {
            return f;
        }
    }
    let mut local: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("PULSE_CONFIG_PATH") {
        if !p.is_empty() {
            local.push(Path::new(&p).join("client.conf"));
        }
    } else {
        let h = home_dir();
        if !h.is_empty() {
            local.push(Path::new(&h).join(".pulse").join("client.conf"));
            if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
                if !x.is_empty() {
                    local.push(Path::new(&x).join("pulse").join("client.conf"));
                }
            }
            local.push(
                Path::new(&h)
                    .join(".config")
                    .join("pulse")
                    .join("client.conf"),
            );
        }
    }
    for f in local.iter().map(|p| p.to_string_lossy().into_owned()) {
        if is_regular_file(&f) {
            return f;
        }
    }
    if is_regular_file("/etc/pulse/client.conf") {
        return "/etc/pulse/client.conf".to_string();
    }
    String::new()
}

fn is_regular_file(path: &str) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file())
        .unwrap_or(false)
}

fn parse_conf(c: &mut ClientConf, path: &str) {
    let Ok(content) = std::fs::read_to_string(path) else {
        return;
    };
    for line in content.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with(';') || l.starts_with('[') {
            continue;
        }
        let Some((k, v)) = l.split_once('=') else {
            continue;
        };
        let v = v.trim();
        match k.trim() {
            "default-server" => c.default_server = v.to_string(),
            "default-sink" => c.default_sink = v.to_string(),
            "default-source" => c.default_source = v.to_string(),
            "cookie-file" => c.cookie_file = v.to_string(),
            _ => {}
        }
    }
}

pub fn load_conf() -> ClientConf {
    let mut c = ClientConf::default();
    let f = config_file();
    if !f.is_empty() {
        parse_conf(&mut c, &f);
        let d_dir = format!("{f}.d");
        if let Ok(rd) = std::fs::read_dir(&d_dir) {
            let mut names: Vec<String> = rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".conf"))
                .collect();
            names.sort();
            for n in names {
                parse_conf(&mut c, &format!("{d_dir}/{n}"));
            }
        }
    }
    if let Ok(v) = std::env::var("PULSE_SERVER") {
        if !v.is_empty() {
            c.default_server = v;
        }
    }
    if let Ok(v) = std::env::var("PULSE_SINK") {
        if !v.is_empty() {
            c.default_sink = v;
        }
    }
    if let Ok(v) = std::env::var("PULSE_SOURCE") {
        if !v.is_empty() {
            c.default_source = v;
        }
    }
    c
}

pub fn machine_id() -> String {
    for f in ["/etc/machine-id", "/var/lib/dbus/machine-id"] {
        if let Ok(b) = std::fs::read_to_string(f) {
            let id = b.trim();
            if !id.is_empty() {
                return id.to_string();
            }
        }
    }
    hostname()
}

pub fn hostname() -> String {
    if let Ok(h) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
        let h = h.trim();
        if !h.is_empty() {
            return h.to_string();
        }
    }
    let mut buf = [0u8; 256];
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if rc == 0 {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        return String::from_utf8_lossy(&buf[..end]).into_owned();
    }
    String::new()
}

pub fn username() -> String {
    unsafe {
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut buf = vec![0u8; 4096];
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        let rc = libc::getpwuid_r(
            libc::getuid(),
            &mut pw,
            buf.as_mut_ptr() as *mut libc::c_char,
            buf.len(),
            &mut result,
        );
        if rc == 0 && !result.is_null() && !pw.pw_name.is_null() {
            return std::ffi::CStr::from_ptr(pw.pw_name)
                .to_string_lossy()
                .into_owned();
        }
    }
    std::env::var("USER").unwrap_or_default()
}

fn parse_servers(list: &str) -> Vec<Address> {
    let mut out = Vec::new();
    let mut id = String::new();
    for s in list.split_whitespace() {
        let mut s = s;
        if let Some(rest) = s.strip_prefix('{') {
            let Some(end) = rest.find('}') else {
                continue;
            };
            if id.is_empty() {
                id = machine_id();
            }
            if &rest[..end] != id.as_str() {
                continue;
            }
            s = &rest[end + 1..];
        }
        if let Some(a) = parse_server(s) {
            out.push(a);
        }
    }
    out
}

fn parse_server(s: &str) -> Option<Address> {
    if s.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix("unix:") {
        if rest.is_empty() {
            return None;
        }
        return Some(Address {
            network: "unix".to_string(),
            addr: rest.to_string(),
        });
    }
    if s.starts_with('/') {
        return Some(Address {
            network: "unix".to_string(),
            addr: s.to_string(),
        });
    }
    if let Some(rest) = s.strip_prefix("tcp4:") {
        return tcp_address("tcp4", rest);
    }
    if let Some(rest) = s.strip_prefix("tcp6:") {
        return tcp_address("tcp6", rest);
    }
    if let Some(rest) = s.strip_prefix("tcp:") {
        return tcp_address("tcp", rest);
    }
    tcp_address("tcp", s)
}

fn tcp_address(network: &str, s: &str) -> Option<Address> {
    if s.is_empty() {
        return None;
    }
    if split_host_port_ok(s) {
        return Some(Address {
            network: network.to_string(),
            addr: s.to_string(),
        });
    }
    Some(Address {
        network: network.to_string(),
        addr: join_host_port(s.trim_matches(|c| c == '[' || c == ']'), DEFAULT_PORT),
    })
}

fn split_host_port_ok(s: &str) -> bool {
    // Mirrors net.SplitHostPort success for common forms.
    if let Some(rest) = s.strip_prefix('[') {
        return rest.contains("]:");
    }
    match s.rfind(':') {
        Some(idx) => idx + 1 < s.len() && s[idx + 1..].bytes().all(|b| b.is_ascii_digit()),
        None => false,
    }
}

fn join_host_port(host: &str, port: &str) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn owned_runtime_dir(dir: &str) -> bool {
    match std::fs::metadata(dir) {
        Err(_) => true,
        Ok(m) => {
            use std::os::unix::fs::MetadataExt;
            m.uid() == unsafe { libc::getuid() }
        }
    }
}

fn user_runtime_socket() -> String {
    if std::env::var("XDG_RUNTIME_DIR").is_ok_and(|v| !v.is_empty()) {
        return String::new();
    }
    format!("/run/user/{}/pulse/native", unsafe { libc::getuid() })
}

fn default_servers() -> Vec<Address> {
    let mut out: Vec<Address> = Vec::new();
    let add = |p: String, out: &mut Vec<Address>| {
        if out.iter().any(|a| a.addr == p) {
            return;
        }
        out.push(Address {
            network: "unix".to_string(),
            addr: p,
        });
    };
    if let Ok(p) = std::env::var("PULSE_RUNTIME_PATH") {
        if !p.is_empty() {
            add(
                Path::new(&p).join("native").to_string_lossy().into_owned(),
                &mut out,
            );
        }
    } else if let Ok(x) = std::env::var("XDG_RUNTIME_DIR") {
        if !x.is_empty() && owned_runtime_dir(&Path::new(&x).join("pulse").to_string_lossy()) {
            add(
                Path::new(&x)
                    .join("pulse")
                    .join("native")
                    .to_string_lossy()
                    .into_owned(),
                &mut out,
            );
        }
    } else {
        let h = home_dir();
        if !h.is_empty() {
            add(
                Path::new(&h)
                    .join(".config")
                    .join("pulse")
                    .join(format!("{}-runtime", machine_id()))
                    .join("native")
                    .to_string_lossy()
                    .into_owned(),
                &mut out,
            );
        }
    }
    let urs = user_runtime_socket();
    if !urs.is_empty() {
        add(urs, &mut out);
    }
    add("/var/run/pulse/native".to_string(), &mut out);
    out
}

pub fn servers(explicit: &str) -> (Vec<Address>, ClientConf) {
    let c = load_conf();
    let list = if explicit.is_empty() {
        c.default_server.clone()
    } else {
        explicit.to_string()
    };
    if !list.is_empty() {
        return (parse_servers(&list), c);
    }
    (default_servers(), c)
}

fn read_cookie(path: &str) -> Option<Vec<u8>> {
    let b = std::fs::read(path).ok()?;
    if b.len() < COOKIE_SIZE {
        return None;
    }
    Some(b[..COOKIE_SIZE].to_vec())
}

pub fn load_cookie(c: &ClientConf) -> Vec<u8> {
    let mut paths: Vec<String> = Vec::new();
    if let Ok(p) = std::env::var("PULSE_COOKIE") {
        if !p.is_empty() {
            paths.push(p);
        }
    }
    if !c.cookie_file.is_empty() {
        paths.push(c.cookie_file.clone());
    }
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        if !x.is_empty() {
            paths.push(
                Path::new(&x)
                    .join("pulse")
                    .join("cookie")
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
    let h = home_dir();
    if !h.is_empty() {
        paths.push(
            Path::new(&h)
                .join(".config")
                .join("pulse")
                .join("cookie")
                .to_string_lossy()
                .into_owned(),
        );
        paths.push(
            Path::new(&h)
                .join(".pulse-cookie")
                .to_string_lossy()
                .into_owned(),
        );
    }
    for p in &paths {
        if let Some(cookie) = read_cookie(p) {
            return cookie;
        }
    }
    vec![0u8; COOKIE_SIZE]
}
