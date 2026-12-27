use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::thread;

use serde::Serialize;

use crate::machine::{Fired, Machine, is_modifier};

const EV_MAX: usize = 0x1f;
const KEY_MAX: usize = 0x2ff;
const EV_KEY_BIT: usize = 1;
const KEY_A: usize = 30;
const KEY_Z: usize = 48;
const BTN_LEFT: u16 = 272;
const BTN_RIGHT: u16 = 273;
const BTN_MIDDLE: u16 = 274;
// EVIOCGBIT(0, 8) and EVIOCGBIT(EV_KEY, 96): read direction only.
const EVIOCGBIT_TYPE: libc::c_ulong = 0x80084520;
const EVIOCGBIT_KEY: libc::c_ulong = 0x80604521;
const INPUT_EVENT_SIZE: usize = 24;

/// Snapshot of the monitor state for introspection.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    pub open: bool,
    pub binds: BTreeMap<String, String>,
    pub devices: Vec<String>,
    pub errors: BTreeMap<String, String>,
}

struct MonitorState {
    binds: HashMap<String, String>,
    open: bool,
    opening: bool,
    warned: bool,
    devices: HashSet<String>,
    errors: HashMap<String, String>,
}

/// Observes evdev devices and fires registered commands when a
/// modifier is pressed and released alone. Devices open lazily on the
/// first non-empty `set_binds`; binds can be swapped any time. All
/// devices feed one shared machine.
struct MonitorInner {
    state: Mutex<MonitorState>,
    machine: Mutex<Machine>,
    input_glob: String,
}

#[derive(Clone)]
pub struct Monitor {
    inner: std::sync::Arc<MonitorInner>,
}

impl Monitor {
    pub fn new() -> Self {
        Self::with_input_glob("/dev/input/event*")
    }

    pub fn with_input_glob(pattern: impl Into<String>) -> Self {
        Self {
            inner: std::sync::Arc::new(MonitorInner {
                state: Mutex::new(MonitorState {
                    binds: HashMap::new(),
                    open: false,
                    opening: false,
                    warned: false,
                    devices: HashSet::new(),
                    errors: HashMap::new(),
                }),
                machine: Mutex::new(Machine::new()),
                input_glob: pattern.into(),
            }),
        }
    }

    pub fn status(&self) -> Status {
        self.inner.status()
    }

    pub fn set_binds(&self, binds: &HashMap<String, String>) {
        self.inner.set_binds(binds);
    }

    #[allow(dead_code)]
    fn handle_event(&self, event_type: u16, code: u16, value: i32) -> &'static str {
        self.inner.handle_event(event_type, code, value)
    }
}

impl MonitorInner {
    pub fn status(&self) -> Status {
        let state = self.state.lock().unwrap();
        let mut devices: Vec<String> = state.devices.iter().cloned().collect();
        devices.sort();
        Status {
            open: state.open,
            binds: state
                .binds
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            devices,
            errors: state
                .errors
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        }
    }

    /// Replaces modifier-alone commands (group → shell command).
    /// Empty commands are dropped; empty map disables.
    pub fn set_binds(self: &std::sync::Arc<Self>, binds: &HashMap<String, String>) {
        let need_open = {
            let mut state = self.state.lock().unwrap();
            state.binds = binds
                .iter()
                .filter(|(_, cmd)| !cmd.is_empty())
                .map(|(group, cmd)| (group.clone(), cmd.clone()))
                .collect();
            if state.open || state.opening || state.binds.is_empty() {
                false
            } else {
                state.opening = true;
                true
            }
        };
        if !need_open {
            return;
        }
        let (opened, devices, errs) = self.open_devices();
        let warn = {
            let mut state = self.state.lock().unwrap();
            state.opening = false;
            state.errors = errs;
            for path in devices {
                state.devices.insert(path);
            }
            if opened {
                state.open = true;
                false
            } else if !state.warned {
                state.warned = true;
                true
            } else {
                false
            }
        };
        if warn {
            println!(
                "keymon: cannot read any /dev/input device — modifier-alone binds are disabled (add the daemon user to the 'input' group)"
            );
        }
    }

    fn current_binds(&self) -> HashMap<String, String> {
        self.state.lock().unwrap().binds.clone()
    }

    #[allow(dead_code)]
    fn handle_event(&self, event_type: u16, code: u16, value: i32) -> &'static str {
        self.machine
            .lock()
            .unwrap()
            .process(event_type, code, value)
    }

    fn reset_machine(&self) {
        self.machine.lock().unwrap().reset();
    }

    fn dispatch(&self, group: &str) {
        let binds = self.current_binds();
        let Some(command) = binds.get(group) else {
            return;
        };
        let fired = Fired {
            group: group.to_string(),
            command: command.clone(),
        };
        println!("keymon: {fired}");
        let command = command.clone();
        thread::spawn(move || {
            if let Err(err) = run_shell(&command) {
                println!("keymon: failed to run {command:?}: {err}");
            }
        });
    }

    fn open_devices(self: &std::sync::Arc<Self>) -> (bool, Vec<String>, HashMap<String, String>) {
        let mut errors: HashMap<String, String> = HashMap::new();
        let matches = glob_input_devices(&self.input_glob);
        let mut opened = false;
        let mut devices: Vec<String> = Vec::new();
        for path in matches {
            let path_str = path.to_string_lossy().into_owned();
            let file = match std::fs::OpenOptions::new().read(true).open(&path) {
                Ok(file) => file,
                Err(err) => {
                    errors.insert(path_str, format!("open: {err}"));
                    continue;
                }
            };
            if !is_keyboard(file.as_raw_fd()) {
                errors.insert(
                    path_str.clone(),
                    "not monitored (no EV_KEY letters, modifiers, or mouse buttons)".to_string(),
                );
                continue;
            }
            devices.push(path_str.clone());
            opened = true;
            let monitor = self.clone();
            thread::spawn(move || {
                monitor.read_loop(path_str, file);
            });
        }
        (opened, devices, errors)
    }

    fn read_loop(&self, path: String, mut file: File) {
        let mut buf = vec![0u8; INPUT_EVENT_SIZE * 64];
        loop {
            match file.read(&mut buf) {
                Ok(0) => {
                    self.on_reader_error(&path, "unexpected EOF".to_string());
                    return;
                }
                Ok(n) => {
                    for chunk in buf[..n].chunks_exact(INPUT_EVENT_SIZE) {
                        let event_type = u16::from_le_bytes([chunk[16], chunk[17]]);
                        let code = u16::from_le_bytes([chunk[18], chunk[19]]);
                        let value =
                            i32::from_le_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]);
                        let group = self.handle_event(event_type, code, value);
                        if !group.is_empty() {
                            self.dispatch(group);
                        }
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    self.on_reader_error(&path, err.to_string());
                    return;
                }
            }
        }
    }

    fn on_reader_error(&self, path: &str, message: String) {
        self.reset_machine();
        {
            let mut state = self.state.lock().unwrap();
            state.devices.remove(path);
            state
                .errors
                .insert(path.to_string(), format!("read: {message}"));
        }
        println!("keymon: {path} reader stopped: {message}");
    }
}

impl Default for Monitor {
    fn default() -> Self {
        Self::new()
    }
}

fn glob_input_devices(pattern: &str) -> Vec<PathBuf> {
    // Patterns are "<dir>/event*"-shaped in practice; list the parent
    // directory and filter by the literal prefix before '*'.
    let (dir, file_pat) = match pattern.rfind('/') {
        Some(idx) => (&pattern[..idx], &pattern[idx + 1..]),
        None => (".", pattern),
    };
    let (prefix, _suffix) = file_pat.split_once('*').unwrap_or((file_pat, ""));
    let Ok(entries) = std::fs::read_dir(if dir.is_empty() { "/" } else { dir }) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().starts_with(prefix))
                .unwrap_or(false)
        })
        .collect();
    out.sort();
    out
}

fn ioctl_bit(fd: i32, request: libc::c_ulong, buf: &mut [u8]) -> Result<(), io::Error> {
    let rc = unsafe { libc::ioctl(fd, request, buf.as_mut_ptr() as *mut libc::c_void) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn is_keyboard(fd: i32) -> bool {
    let mut type_bits = [0u8; 8];
    if ioctl_bit(fd, EVIOCGBIT_TYPE, &mut type_bits).is_err() {
        return false;
    }
    if type_bits[EV_KEY_BIT / 8] & (1 << (EV_KEY_BIT % 8)) == 0 {
        return false;
    }
    let mut key_bits = [0u8; 96];
    if ioctl_bit(fd, EVIOCGBIT_KEY, &mut key_bits).is_err() {
        return false;
    }
    let has_bit = |code: usize| -> bool {
        code / 8 < key_bits.len() && key_bits[code / 8] & (1 << (code % 8)) != 0
    };
    for code in KEY_A..=KEY_Z {
        if has_bit(code) {
            return true;
        }
    }
    for code in [125usize, 126, 56, 100, 29, 97, 42, 54] {
        if has_bit(code) {
            return true;
        }
    }
    for code in [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE] {
        if has_bit(code as usize) {
            return true;
        }
    }
    let _ = (EV_MAX, KEY_MAX);
    let _ = is_modifier(0);
    false
}

fn run_shell(command: &str) -> Result<(), String> {
    let mut child = Command::new("sh");
    child.args(["-c", command]);
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        use std::os::unix::process::CommandExt;
        child.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    child
        .status()
        .map_err(|e| e.to_string())
        .and_then(|status| {
            if status.success() {
                Ok(())
            } else {
                Err(format!("exit status {}", status.code().unwrap_or(1)))
            }
        })
}

// Keep File import used in all cfg paths.
#[allow(dead_code)]
fn _file_from_raw(fd: i32) -> File {
    unsafe { File::from_raw_fd(fd) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_binds_without_devices_warns_once_and_stays_closed() {
        let monitor = Monitor::with_input_glob("/nonexistent-axctl-input/event*");
        let mut binds = HashMap::new();
        binds.insert("SUPER".to_string(), "launcher".to_string());
        monitor.set_binds(&binds);
        let status = monitor.status();
        assert!(!status.open);
        assert_eq!(status.binds.get("SUPER"), Some(&"launcher".to_string()));
        // Second call retries opening (still closed) without panicking.
        monitor.set_binds(&binds);
        assert!(!monitor.status().open);
    }

    #[test]
    fn handle_event_fires_group() {
        let monitor = Monitor::new();
        assert_eq!(monitor.handle_event(1, 125, 1), "");
        assert_eq!(monitor.handle_event(1, 125, 0), "SUPER");
    }

    #[test]
    fn empty_binds_do_not_open() {
        let monitor = Monitor::with_input_glob("/nonexistent-axctl-input/event*");
        monitor.set_binds(&HashMap::new());
        assert!(!monitor.status().open);
    }

    #[test]
    fn empty_commands_are_dropped() {
        let monitor = Monitor::with_input_glob("/nonexistent-axctl-input/event*");
        let mut binds = HashMap::new();
        binds.insert("SUPER".to_string(), String::new());
        monitor.set_binds(&binds);
        assert!(monitor.status().binds.is_empty());
        assert!(!monitor.status().open);
    }
}
