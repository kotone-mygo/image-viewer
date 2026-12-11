//! Fixed-argv external tools: timeout, SIGKILL + `wait`, stderr tail
//! (v1.1 spec §3.5). Used by the PDF decoder and the poppler probe.

use std::ffi::OsString;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::core::ViewerError;

/// `poppler-utils` is the only runtime tool dependency in v1.1 (§2.3).
pub const POPPLER: &str = "poppler-utils";
/// Keep only the tail of stderr; the whole transcript goes to the log (§3.5).
pub const STDERR_TAIL: usize = 4 * 1024;

/// Probe a tool without a version floor (§2.3). `pdftoppm -v` prints on stderr
/// and exits 0. The result is cached for the process lifetime.
pub fn tool_available(tool: &str) -> bool {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Vec<(&'static str, bool)>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(Vec::new()));
    let mut cache = cache.lock().unwrap();
    if let Some((_, ok)) = cache.iter().find(|(name, _)| *name == tool) {
        return *ok;
    }
    let ok = Command::new(tool)
        .arg("-v")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    cache.push((Box::leak(tool.to_owned().into_boxed_str()), ok));
    ok
}

#[derive(Debug)]
pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr_tail: String,
    pub status: Option<i32>,
}

/// Run `tool` with a fixed argv, null stdin, captured stdout and bounded
/// stderr. On timeout the child is killed and reaped; a failed spawn or a
/// non-zero exit becomes `ViewerError` (spec §3.6).
pub fn run(
    tool: &'static str,
    args: &[OsString],
    timeout: Duration,
    capture_stdout: bool,
) -> Result<Output, ViewerError> {
    let mut command = Command::new(tool);
    command
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(if capture_stdout {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ViewerError::unavailable_dependency(POPPLER));
        }
        Err(error) => {
            return Err(ViewerError::External {
                tool,
                status: None,
                stderr_tail: error.to_string(),
            });
        }
    };

    let stderr = child.stderr.take();
    let mut capture_stderr = false;
    let (stderr_tx, stderr_rx) = mpsc::channel::<String>();
    if let Some(mut pipe) = stderr {
        capture_stderr = true;
        std::thread::Builder::new()
            .name(format!("{tool}-stderr"))
            .spawn(move || {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                while let Ok(n) = pipe.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.len() > STDERR_TAIL * 4 {
                        let keep = buf.split_off(buf.len() - STDERR_TAIL * 2);
                        buf = keep;
                    }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                let _ = stderr_tx.send(text);
            })
            .ok();
    }

    let stdout = child.stdout.take();
    let mut capture_stdout = false;
    let (stdout_tx, stdout_rx) = mpsc::channel::<Vec<u8>>();
    if let Some(mut pipe) = stdout {
        capture_stdout = true;
        std::thread::Builder::new()
            .name(format!("{tool}-stdout"))
            .spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.read_to_end(&mut buf);
                let _ = stdout_tx.send(buf);
            })
            .ok();
    }

    let started = Instant::now();
    let epoch = crate::decode::cancel_generation();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }
        if crate::decode::cancel_generation() != epoch {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ViewerError::internal("external tool cancelled"));
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ViewerError::External {
                tool,
                status: None,
                stderr_tail: String::from("timeout"),
            });
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let code = status.and_then(|status| status.code());
    let stderr_tail = if capture_stderr {
        stderr_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let stderr_tail = tail(&stderr_tail, STDERR_TAIL);
    let stdout = if capture_stdout {
        stdout_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    if !status.is_some_and(|status| status.success()) {
        return Err(ViewerError::External {
            tool,
            status: code,
            stderr_tail,
        });
    }
    Ok(Output {
        stdout,
        stderr_tail,
        status: code,
    })
}

fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut start = text.len() - max;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_owned()
}

/// Unique scratch directory for a rendered page, removed on drop.
pub struct ScratchDir {
    path: std::path::PathBuf,
}

impl ScratchDir {
    pub fn new(tag: &str) -> Result<ScratchDir, ViewerError> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("image-viewer-{tag}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).map_err(|error| ViewerError::Io {
            path: path.clone(),
            kind: error.kind(),
        })?;
        Ok(ScratchDir { path })
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_keeps_the_end() {
        assert_eq!(tail("abcdef", 3), "def");
        assert_eq!(tail("abc", 10), "abc");
    }

    #[test]
    fn missing_tool_is_unavailable() {
        let err = run(
            "image-viewer-no-such-tool",
            &[],
            Duration::from_millis(100),
            false,
        )
        .unwrap_err();
        assert!(matches!(err, ViewerError::Unavailable { .. }));
    }

    #[cfg(unix)]
    #[test]
    fn timeout_kills_the_child() {
        let err = run(
            "sh",
            &["-c".into(), "sleep 5".into()],
            Duration::from_millis(100),
            false,
        )
        .unwrap_err();
        assert!(matches!(err, ViewerError::External { .. }));
    }
}
