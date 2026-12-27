use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use regex::Regex;

use crate::{Device, KIND_DDC, clamp01};

/// Optional external-tool seam: production runs real tools when
/// present; tests inject fakes. Tools are consulted only after the
/// native path has already failed.
pub trait ToolRunner: Send + Sync {
    fn output(&self, name: &str, args: &[&str]) -> Result<String, String>;
    fn run(&self, name: &str, args: &[&str]) -> Result<(), String>;
    fn available(&self, name: &str) -> bool;
}

pub struct SystemToolRunner;

const TOOL_TIMEOUT: Duration = Duration::from_secs(5);

fn run_with_timeout(name: &str, args: &[&str], timeout: Duration) -> Result<Output, String> {
    let mut child = Command::new(name)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout = Vec::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_end(&mut stdout);
                }
                let mut stderr = Vec::new();
                if let Some(mut pipe) = child.stderr.take() {
                    let _ = pipe.read_to_end(&mut stderr);
                }
                return Ok(Output {
                    status,
                    stdout,
                    stderr,
                });
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{name} timed out after {}s", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err.to_string()),
        }
    }
}

impl ToolRunner for SystemToolRunner {
    fn output(&self, name: &str, args: &[&str]) -> Result<String, String> {
        let output = run_with_timeout(name, args, TOOL_TIMEOUT)?;
        if !output.status.success() {
            return Err(format!("exit status {}", output.status.code().unwrap_or(1)));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn run(&self, name: &str, args: &[&str]) -> Result<(), String> {
        let output = run_with_timeout(name, args, TOOL_TIMEOUT)?;
        if !output.status.success() {
            return Err(format!("exit status {}", output.status.code().unwrap_or(1)));
        }
        Ok(())
    }

    fn available(&self, name: &str) -> bool {
        look_path(name).is_some()
    }
}

fn look_path(name: &str) -> Option<std::path::PathBuf> {
    if name.contains('/') {
        let path = std::path::PathBuf::from(name);
        return is_executable(&path).then_some(path);
    }
    let path_var = std::env::var("PATH").ok()?;
    for dir in path_var.split(':') {
        let dir = if dir.is_empty() { "." } else { dir };
        let candidate = std::path::PathBuf::from(dir).join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(path: &std::path::Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

pub(crate) fn parse_vcp_get(out: &str) -> Option<(f64, f64)> {
    let re = Regex::new(r"current\s+value\s*=\s*(\d+).*?max\s+value\s*=\s*(\d+)").unwrap();
    let captures = re.captures(out)?;
    let current: f64 = captures[1].parse().ok()?;
    let max: f64 = captures[2].parse().ok()?;
    if max <= 0.0 {
        return None;
    }
    Some((current / max, max))
}

pub(crate) fn parse_ddc_detect(out: &str) -> Vec<Device> {
    let mut devices = Vec::new();
    let mut current: Option<Device> = None;
    for raw in out.lines() {
        let line = raw.trim();
        if line.starts_with("Display ") {
            if let Some(device) = current.take()
                && !device.bus.is_empty()
            {
                devices.push(device);
            }
            current = Some(Device {
                kind: KIND_DDC.to_string(),
                ..Default::default()
            });
            continue;
        }
        let Some(device) = current.as_mut() else {
            continue;
        };
        if let Some(rest) = line.strip_prefix("I2C bus:") {
            if let Some(idx) = rest.rfind("/dev/i2c-") {
                let after = &rest[idx + "/dev/i2c-".len()..];
                if let Some(bus) = after.split_whitespace().next() {
                    // Go takes the first whitespace-delimited field.
                    let bus = bus.trim();
                    device.bus = bus.to_string();
                    device.name = format!("ddc-{bus}");
                    device.key = format!("ddc-{bus}");
                }
            }
        }
        if let Some(model) = line.strip_prefix("Monitor:") {
            device.model = model.trim().to_string();
        }
    }
    if let Some(device) = current
        && !device.bus.is_empty()
    {
        devices.push(device);
    }
    devices
}

pub(crate) fn fallback_enumerate_ddc(runner: &dyn ToolRunner) -> Result<Vec<Device>, String> {
    let out = runner.output("ddcutil", &["detect", "--brief"])?;
    Ok(parse_ddc_detect(&out))
}

pub(crate) fn fallback_read_ddc(runner: &dyn ToolRunner, bus: &str) -> Result<f64, String> {
    if !runner.available("ddcutil") {
        return Err("ddcutil not available".to_string());
    }
    let out = runner.output("ddcutil", &["-b", bus, "getvcp", "10"])?;
    parse_vcp_get(&out)
        .map(|(value, _)| value)
        .ok_or_else(|| "could not parse ddcutil getvcp output".to_string())
}

pub(crate) fn fallback_apply_ddc(
    runner: &dyn ToolRunner,
    bus: &str,
    pct: i64,
) -> Result<(), String> {
    if !runner.available("ddcutil") {
        return Err("ddcutil not available".to_string());
    }
    let pct = pct.clamp(0, 100);
    runner.run("ddcutil", &["-b", bus, "setvcp", "10", &pct.to_string()])
}

pub(crate) fn fallback_read_backlight(
    runner: &dyn ToolRunner,
    kernel_device: &str,
) -> Result<f64, String> {
    if !runner.available("brightnessctl") {
        return Err("brightnessctl not available".to_string());
    }
    let mut args: Vec<&str> = Vec::new();
    if !kernel_device.is_empty() {
        args.push("-d");
        args.push(kernel_device);
    }
    let mut cur_args = args.clone();
    cur_args.push("g");
    let cur_out = runner.output("brightnessctl", &cur_args)?;
    let mut max_args = args;
    max_args.push("m");
    let max_out = runner.output("brightnessctl", &max_args)?;
    let current: f64 = cur_out
        .trim()
        .parse()
        .map_err(|_| "brightnessctl returned invalid numbers".to_string())?;
    let max: f64 = max_out
        .trim()
        .parse()
        .map_err(|_| "brightnessctl returned invalid numbers".to_string())?;
    if max <= 0.0 {
        return Err("brightnessctl returned invalid numbers".to_string());
    }
    Ok(clamp01(current / max))
}

pub(crate) fn fallback_apply_backlight(
    runner: &dyn ToolRunner,
    kernel_device: &str,
    value: f64,
) -> Result<(), String> {
    if !runner.available("brightnessctl") {
        return Err("brightnessctl not available".to_string());
    }
    let mut pct = (clamp01(value) * 100.0 + 0.5) as i64;
    if pct < 1 {
        pct = 1;
    }
    if pct > 100 {
        pct = 100;
    }
    let mut args: Vec<String> = Vec::new();
    if !kernel_device.is_empty() {
        args.push("-d".into());
        args.push(kernel_device.to_string());
    }
    args.push("--class".into());
    args.push("backlight".into());
    args.push("s".into());
    args.push(format!("{pct}%"));
    args.push("--quiet".into());
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    runner.run("brightnessctl", &arg_refs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_detect_output() {
        let out = "Display 1\n   I2C bus:  /dev/i2c-3\n   Monitor:  DEL1234\nDisplay 2\n   I2C bus:  /dev/i2c-9 extra\n";
        let devices = parse_ddc_detect(out);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].bus, "3");
        assert_eq!(devices[0].name, "ddc-3");
        assert_eq!(devices[0].model, "DEL1234");
        assert_eq!(devices[1].bus, "9");
    }

    #[test]
    fn parse_vcp_output() {
        assert_eq!(
            parse_vcp_get(
                "VCP 10 Current value is:\n      current value =    75, max value =   100\n"
            ),
            Some((0.75, 100.0))
        );
        assert_eq!(parse_vcp_get("garbage"), None);
    }
}
