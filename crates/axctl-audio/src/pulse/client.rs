//! Connection core: dialing, handshake, request/response demux with a
//! reader thread, mirroring Go `pulse/client.go`.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::commands as cmd;
use super::config::{self, Address, ClientConf};
use super::errors::{PulseError, Result};
use super::events::{MASK_ALL, Subscription};
use super::frame::{self, CONTROL_CHANNEL, NO_TAG};
use super::tagstruct::{Decoder, Encoder};
use super::types::Proplist;

pub const PROTOCOL_VERSION: u32 = 35;
pub const MIN_VERSION: i32 = 13;
const VERSION_MASK: u32 = 0xFFFF;

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub server: String,
    pub name: String,
    pub properties: Proplist,
}

enum Conn {
    Unix(UnixStream),
    Tcp(TcpStream),
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Conn::Unix(s) => s.read(buf),
            Conn::Tcp(s) => s.read(buf),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Conn::Unix(s) => s.write(buf),
            Conn::Tcp(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Conn::Unix(s) => s.flush(),
            Conn::Tcp(s) => s.flush(),
        }
    }
}

impl Conn {
    fn shutdown(&self) {
        match self {
            Conn::Unix(s) => {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
            Conn::Tcp(s) => {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    fn set_write_timeout(&self, t: Option<Duration>) {
        match self {
            Conn::Unix(s) => {
                let _ = s.set_write_timeout(t);
            }
            Conn::Tcp(s) => {
                let _ = s.set_write_timeout(t);
            }
        }
    }

    fn clone_stream(&self) -> io::Result<Conn> {
        match self {
            Conn::Unix(s) => Ok(Conn::Unix(s.try_clone()?)),
            Conn::Tcp(s) => Ok(Conn::Tcp(s.try_clone()?)),
        }
    }
}

struct Inner {
    pending: HashMap<u32, std::sync::mpsc::Sender<(u32, Vec<u8>)>>,
    tag_counter: u32,
    err: Option<PulseError>,
    version: i32,
    index: u32,
    sub: Option<Arc<Subscription>>,
    mask: u32,
    sub_gen: u64,
}

struct ClientState {
    writer: Mutex<Conn>,
    inner: Mutex<Inner>,
    write_lock: Mutex<()>,
    sub_lock: Mutex<()>,
    addr: Address,
    conf: ClientConf,
}

#[derive(Clone)]
pub struct Client {
    s: Arc<ClientState>,
}

pub fn connect(timeout: Duration, o: Options) -> Result<Client> {
    let (addrs, conf) = config::servers(&o.server);
    if addrs.is_empty() {
        return Err(PulseError::Message("pulse: no server address".to_string()));
    }
    let deadline = std::time::Instant::now() + timeout;
    let mut errs: Vec<String> = Vec::new();
    for a in &addrs {
        match dial(a, &conf, &o, deadline) {
            Ok(c) => return Ok(c),
            Err(e) => {
                let fatal = e.is_fatal_connect();
                errs.push(format!("{} {}: {e}", a.network, a.addr));
                if fatal || std::time::Instant::now() >= deadline {
                    break;
                }
            }
        }
    }
    Err(PulseError::Message(format!(
        "pulse: connect: {}",
        errs.join("\n")
    )))
}

fn dial(
    a: &Address,
    conf: &ClientConf,
    o: &Options,
    deadline: std::time::Instant,
) -> Result<Client> {
    let mut wait = Duration::from_millis(1);
    loop {
        let conn_result = if a.network == "unix" {
            UnixStream::connect(&a.addr).map(Conn::Unix)
        } else if a.network == "tcp" || a.network == "tcp4" || a.network == "tcp6" {
            TcpStream::connect(&a.addr).map(Conn::Tcp)
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("unknown network {}", a.network),
            ))
        };
        match conn_result {
            Ok(conn) => {
                return start(conn, a.clone(), conf.clone(), o, deadline);
            }
            Err(e) => {
                if e.raw_os_error() != Some(libc::EAGAIN) {
                    return Err(PulseError::Disconnected(e.to_string()));
                }
                if std::time::Instant::now() >= deadline {
                    return Err(PulseError::Disconnected(e.to_string()));
                }
                std::thread::sleep(wait);
                wait = (wait * 2).min(Duration::from_millis(100));
            }
        }
    }
}

fn start(
    conn: Conn,
    addr: Address,
    conf: ClientConf,
    o: &Options,
    deadline: std::time::Instant,
) -> Result<Client> {
    let write_conn = conn
        .clone_stream()
        .map_err(|e| PulseError::Disconnected(e.to_string()))?;
    let state = Arc::new(ClientState {
        writer: Mutex::new(write_conn),
        inner: Mutex::new(Inner {
            pending: HashMap::new(),
            tag_counter: 0,
            err: None,
            version: 0,
            index: 0,
            sub: None,
            mask: 0,
            sub_gen: 0,
        }),
        write_lock: Mutex::new(()),
        sub_lock: Mutex::new(()),
        addr,
        conf,
    });
    let client = Client { s: state.clone() };
    {
        let read_client = client.clone();
        let mut read_conn = conn;
        std::thread::spawn(move || read_loop(read_client, &mut read_conn));
    }
    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
    if let Err(e) = client.handshake(o, remaining) {
        client.fail(e.clone());
        return Err(e);
    }
    Ok(client)
}

impl Client {
    fn handshake(&self, o: &Options, timeout: Duration) -> Result<()> {
        let cookie = config::load_cookie(&self.s.conf);
        let mut d = self.round_trip(
            cmd::CMD_AUTH,
            timeout,
            |e| {
                e.u32(PROTOCOL_VERSION);
                e.arbitrary(&cookie);
            },
            true,
        )?;
        let v = (d.u32() & VERSION_MASK) as i32;
        d.finish()?;
        if v < MIN_VERSION {
            return Err(PulseError::Message(format!(
                "pulse: server protocol version {v}, need {MIN_VERSION}"
            )));
        }
        self.s.inner.lock().unwrap().version = v.min(PROTOCOL_VERSION as i32);

        let props = client_properties(o);
        let mut d = self.request(cmd::CMD_SET_CLIENT_NAME, timeout, |e| e.proplist(&props))?;
        let index = d.u32();
        if index == NO_TAG {
            return Err(PulseError::protocol("server assigned invalid client index"));
        }
        self.s.inner.lock().unwrap().index = index;
        d.finish()
    }

    pub fn close(&self) {
        self.fail(PulseError::Closed);
    }

    pub fn err(&self) -> Option<PulseError> {
        self.s.inner.lock().unwrap().err.clone()
    }

    pub fn is_failed(&self) -> bool {
        self.err().is_some()
    }

    pub fn version(&self) -> i32 {
        self.s.inner.lock().unwrap().version
    }

    #[allow(dead_code)]
    pub fn index(&self) -> u32 {
        self.s.inner.lock().unwrap().index
    }

    pub fn server_string(&self) -> String {
        format!("{}:{}", self.s.addr.network, self.s.addr.addr)
    }

    fn fail(&self, err: PulseError) {
        let sub = {
            let mut inner = self.s.inner.lock().unwrap();
            if inner.err.is_some() {
                return;
            }
            inner.err = Some(err);
            inner.pending.clear();
            inner.sub.take()
        };
        self.s.writer.lock().unwrap().shutdown();
        if let Some(sub) = sub {
            sub.close();
        }
    }

    fn register(&self) -> (u32, std::sync::mpsc::Receiver<(u32, Vec<u8>)>) {
        let mut inner = self.s.inner.lock().unwrap();
        loop {
            inner.tag_counter = inner.tag_counter.wrapping_add(1);
            if inner.tag_counter == NO_TAG {
                inner.tag_counter = 0;
                continue;
            }
            if !inner.pending.contains_key(&inner.tag_counter) {
                break;
            }
        }
        let tag = inner.tag_counter;
        let (tx, rx) = std::sync::mpsc::channel();
        inner.pending.insert(tag, tx);
        (tag, rx)
    }

    fn unregister(&self, tag: u32) {
        self.s.inner.lock().unwrap().pending.remove(&tag);
    }

    fn write_frame(&self, bytes: &[u8], with_credentials: bool, timeout: Duration) -> Result<()> {
        let _guard = self.s.write_lock.lock().unwrap();
        if let Some(e) = self.err() {
            return Err(e);
        }
        let mut conn = self.s.writer.lock().unwrap();
        conn.set_write_timeout(Some(timeout));
        let result = if with_credentials {
            write_with_credentials(&mut conn, bytes)
        } else {
            conn.write_all(bytes)
        };
        conn.set_write_timeout(None);
        result.map_err(|e| {
            if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut {
                PulseError::Timeout
            } else {
                PulseError::Disconnected(e.to_string())
            }
        })
    }

    pub(crate) fn request(
        &self,
        command: u32,
        timeout: Duration,
        body: impl Fn(&mut Encoder),
    ) -> Result<Decoder> {
        self.round_trip(command, timeout, body, false)
    }

    pub(crate) fn round_trip(
        &self,
        command: u32,
        timeout: Duration,
        body: impl Fn(&mut Encoder),
        with_credentials: bool,
    ) -> Result<Decoder> {
        if let Some(e) = self.err() {
            return Err(e);
        }
        let (tag, rx) = self.register();
        let frame = match frame::control_frame(command, tag, &body) {
            Ok(f) => f,
            Err(e) => {
                self.unregister(tag);
                return Err(e);
            }
        };
        if let Err(e) = self.write_frame(&frame, with_credentials, timeout) {
            self.unregister(tag);
            match e {
                PulseError::Timeout => return Err(PulseError::Timeout),
                PulseError::Closed => return Err(PulseError::Closed),
                other => {
                    let wrapped = PulseError::Disconnected(other.to_string());
                    self.fail(wrapped.clone());
                    return Err(self.err().unwrap_or(wrapped));
                }
            }
        }
        match rx.recv_timeout(timeout) {
            Ok((reply_cmd, payload)) => reply_decoder(reply_cmd, payload),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                self.unregister(tag);
                Err(PulseError::Timeout)
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                Err(self.err().unwrap_or(PulseError::Closed))
            }
        }
    }

    pub(crate) fn ack(
        &self,
        command: u32,
        timeout: Duration,
        body: impl Fn(&mut Encoder),
    ) -> Result<()> {
        let mut d = self.request(command, timeout, body)?;
        d.finish()
    }

    pub(crate) fn need(&self, version: i32) -> Result<()> {
        if self.version() < version {
            return Err(PulseError::Server(super::errors::ERR_NOT_SUPPORTED));
        }
        Ok(())
    }

    pub fn subscribe(
        &self,
        mask: u32,
        timeout: Duration,
    ) -> Result<std::sync::mpsc::Receiver<super::events::Event>> {
        if mask == 0 || mask & !MASK_ALL != 0 {
            return Err(PulseError::Server(3));
        }
        let _sub_guard = self.s.sub_lock.lock().unwrap();
        let sub = Arc::new(Subscription::new(mask));
        let (prev, generation) = {
            let mut inner = self.s.inner.lock().unwrap();
            let prev = inner.sub.take();
            inner.sub_gen = inner.sub_gen.wrapping_add(1);
            let generation = inner.sub_gen;
            inner.sub = Some(sub.clone());
            inner.mask = mask;
            (prev, generation)
        };
        if let Err(e) = self.ack(cmd::CMD_SUBSCRIBE, timeout, |enc| enc.u32(mask)) {
            self.clear_subscription(&sub);
            sub.close();
            if let Some(prev) = prev {
                prev.close();
            }
            return Err(e);
        }
        if let Some(prev) = prev {
            prev.close();
        }
        let watch_client = self.clone();
        let watch_sub = sub.clone();
        std::thread::spawn(move || watch_client.watch_subscription(watch_sub, generation));
        Ok(sub.receiver())
    }

    fn clear_subscription(&self, sub: &Arc<Subscription>) {
        let mut inner = self.s.inner.lock().unwrap();
        if inner.sub.as_ref().is_some_and(|s| Arc::ptr_eq(s, sub)) {
            inner.sub = None;
            inner.mask = 0;
        }
    }

    fn watch_subscription(&self, sub: Arc<Subscription>, generation: u64) {
        // Block until the subscription closes or the client fails.
        loop {
            if sub.is_closed() || self.err().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        sub.close();
        self.clear_subscription(&sub);
        if self.err().is_some() {
            return;
        }
        let _sub_guard = self.s.sub_lock.lock().unwrap();
        let is_current = { self.s.inner.lock().unwrap().sub_gen == generation };
        if !is_current {
            return;
        }
        // Best-effort unsubscribe (bounded), serialized against new
        // subscriptions by the sub_lock and the generation check above.
        let _ = self.ack(cmd::CMD_SUBSCRIBE, Duration::from_secs(3), |enc| enc.u32(0));
    }

    pub(crate) fn on_subscribe_event(&self, payload: &[u8]) -> Result<()> {
        let mut d = Decoder::new(payload.to_vec());
        let ev = d.u32();
        let index = d.u32();
        d.finish()?;
        let facility = ev & 0x0F;
        let (sub, mask) = {
            let inner = self.s.inner.lock().unwrap();
            (inner.sub.clone(), inner.mask)
        };
        if let Some(sub) = sub {
            if mask & (1u32 << facility) != 0 {
                sub.push(super::events::Event {
                    facility,
                    event_type: ev & 0x30,
                    index,
                });
            }
        }
        Ok(())
    }
}

fn reply_decoder(command: u32, payload: Vec<u8>) -> Result<Decoder> {
    let mut d = Decoder::new(payload);
    match command {
        cmd::CMD_REPLY => Ok(d),
        cmd::CMD_ERROR => {
            let code = d.u32();
            d.finish()?;
            Err(PulseError::Server(code))
        }
        other => Err(PulseError::protocol(&format!("reply command {other}"))),
    }
}

fn read_loop(client: Client, conn: &mut Conn) {
    loop {
        let frame = match frame::read_frame(conn) {
            Ok(f) => f,
            Err(e) => {
                client.fail(e);
                return;
            }
        };
        if frame.channel != CONTROL_CHANNEL {
            continue;
        }
        let mut d = Decoder::new(frame.payload.clone());
        let command = d.u32();
        let tag = d.u32();
        if d.err.is_some() {
            client.fail(d.err.take().unwrap());
            return;
        }
        if command == cmd::CMD_REPLY || command == cmd::CMD_ERROR {
            let payload = d.b[d.pos..].to_vec();
            let ch = {
                let mut inner = client.s.inner.lock().unwrap();
                inner.pending.remove(&tag)
            };
            if let Some(ch) = ch {
                let _ = ch.send((command, payload));
            }
            continue;
        }
        if command == cmd::CMD_SUBSCRIBE_EVENT {
            let payload = d.b[d.pos..].to_vec();
            if let Err(e) = client.on_subscribe_event(&payload) {
                client.fail(e);
                return;
            }
            continue;
        }
    }
}

fn write_with_credentials(conn: &mut Conn, bytes: &[u8]) -> io::Result<()> {
    match conn {
        Conn::Unix(stream) => {
            let creds = libc::ucred {
                pid: unsafe { libc::getpid() },
                uid: unsafe { libc::getuid() },
                gid: unsafe { libc::getgid() },
            };
            send_with_creds(stream, bytes, &creds)
        }
        Conn::Tcp(s) => s.write_all(bytes),
    }
}

#[repr(C, align(8))]
struct CmsgBuf([u8; 64]);

fn send_with_creds(stream: &UnixStream, bytes: &[u8], creds: &libc::ucred) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let mut iov = libc::iovec {
        iov_base: bytes.as_ptr() as *mut libc::c_void,
        iov_len: bytes.len(),
    };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    let cmsg_space = unsafe { libc::CMSG_SPACE(std::mem::size_of::<libc::ucred>() as u32) };
    assert!((cmsg_space as usize) <= 64);
    let mut cbuf = CmsgBuf([0u8; 64]);
    msg.msg_control = cbuf.0.as_mut_ptr() as *mut libc::c_void;
    msg.msg_controllen = cmsg_space as usize;
    unsafe {
        let cmsg = libc::CMSG_FIRSTHDR(&msg);
        (*cmsg).cmsg_level = libc::SOL_SOCKET;
        (*cmsg).cmsg_type = libc::SCM_CREDENTIALS;
        (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<libc::ucred>() as u32) as usize;
        let data = libc::CMSG_DATA(cmsg) as *mut libc::ucred;
        *data = *creds;
    }
    let n = unsafe { libc::sendmsg(stream.as_raw_fd(), &msg, libc::MSG_NOSIGNAL) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    if (n as usize) < bytes.len() {
        let mut s2 = stream;
        s2.write_all(&bytes[n as usize..])?;
    }
    Ok(())
}

fn client_properties(o: &Options) -> Proplist {
    let mut p = Proplist::new();
    let argv0 = std::env::args().next().unwrap_or_default();
    let base = base_name(&argv0);
    let name = if o.name.is_empty() {
        base.clone()
    } else {
        o.name.clone()
    };
    p.insert("application.name".to_string(), name);
    p.insert(
        "application.process.id".to_string(),
        unsafe { libc::getpid() }.to_string(),
    );
    p.insert("application.process.binary".to_string(), base);
    p.insert(
        "application.process.machine_id".to_string(),
        config::machine_id(),
    );
    let host = config::hostname();
    if !host.is_empty() {
        p.insert("application.process.host".to_string(), host);
    }
    let user = config::username();
    if !user.is_empty() {
        p.insert("application.process.user".to_string(), user);
    }
    if let Ok(l) = std::env::var("LANG") {
        if !l.is_empty() {
            p.insert("application.language".to_string(), l);
        }
    }
    for (k, v) in &o.properties {
        p.insert(k.clone(), v.clone());
    }
    p
}

fn base_name(path: &str) -> String {
    if path.is_empty() {
        return path.to_string();
    }
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(i) => trimmed[i + 1..].to_string(),
        None => trimmed.to_string(),
    }
}
