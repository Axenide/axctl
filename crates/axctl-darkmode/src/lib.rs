use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Narrow command seam (production runs `gsettings`).
pub trait CommandRunner: Send + Sync {
    fn output(&self, name: &str, args: &[&str]) -> Result<String, String>;
    fn run(&self, name: &str, args: &[&str]) -> Result<(), String>;
}

pub struct SystemRunner;

const GSETTINGS_TIMEOUT: Duration = Duration::from_secs(2);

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
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err.to_string()),
        }
    }
}

impl CommandRunner for SystemRunner {
    fn output(&self, name: &str, args: &[&str]) -> Result<String, String> {
        let output = run_with_timeout(name, args, GSETTINGS_TIMEOUT)?;
        if !output.status.success() {
            return Err(format!("exit status {}", output.status.code().unwrap_or(1)));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn run(&self, name: &str, args: &[&str]) -> Result<(), String> {
        let output = run_with_timeout(name, args, GSETTINGS_TIMEOUT)?;
        if !output.status.success() {
            return Err(format!("exit status {}", output.status.code().unwrap_or(1)));
        }
        Ok(())
    }
}

/// Dark/light color-scheme service backed by `gsettings`.
pub struct Service<R: CommandRunner = SystemRunner> {
    runner: R,
}

impl Service<SystemRunner> {
    pub fn new() -> Self {
        Self::with_runner(SystemRunner)
    }
}

impl Default for Service<SystemRunner> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: CommandRunner> Service<R> {
    pub fn with_runner(runner: R) -> Self {
        Self { runner }
    }

    fn preferred_color_scheme(&self) -> Result<String, String> {
        let out = self
            .runner
            .output(
                "gsettings",
                &["get", "org.gnome.desktop.interface", "color-scheme"],
            )
            .map_err(|e| format!("gsettings get failed: {e}"))?;
        Ok(out.trim().trim_matches('\'').to_string())
    }

    pub fn is_dark_mode(&self) -> Result<bool, String> {
        Ok(self.preferred_color_scheme()? == "prefer-dark")
    }

    pub fn set_dark_mode(&self, on: bool) -> Result<(), String> {
        let scheme = if on { "prefer-dark" } else { "prefer-light" };
        self.runner
            .run(
                "gsettings",
                &["set", "org.gnome.desktop.interface", "color-scheme", scheme],
            )
            .map_err(|e| format!("gsettings set failed: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeRunner {
        get_out: Result<String, String>,
        calls: Mutex<Vec<Vec<String>>>,
    }

    impl CommandRunner for FakeRunner {
        fn output(&self, _name: &str, args: &[&str]) -> Result<String, String> {
            self.calls
                .lock()
                .unwrap()
                .push(args.iter().map(|s| s.to_string()).collect());
            self.get_out.clone()
        }
        fn run(&self, _name: &str, args: &[&str]) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(args.iter().map(|s| s.to_string()).collect());
            Ok(())
        }
    }

    #[test]
    fn reads_and_writes_scheme() {
        let service = Service::with_runner(FakeRunner {
            get_out: Ok("'prefer-dark'\n".into()),
            calls: Mutex::new(Vec::new()),
        });
        assert!(service.is_dark_mode().unwrap());
        service.set_dark_mode(false).unwrap();
        let calls = service.runner.calls.lock().unwrap();
        assert_eq!(calls[1][3], "prefer-light");
    }

    #[test]
    fn errors_are_prefixed() {
        let service = Service::with_runner(FakeRunner {
            get_out: Err("exit status 1".into()),
            calls: Mutex::new(Vec::new()),
        });
        assert_eq!(
            service.is_dark_mode().unwrap_err(),
            "gsettings get failed: exit status 1"
        );
    }
}
