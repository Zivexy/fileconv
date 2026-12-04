//! Platform Abstraction Layer: filesystem, processes, temporary storage.
//!
//! Engines and the pipeline talk only to [`PlatformAdapter`]; they never use
//! `std::process` or hard-coded paths directly. This keeps Windows / Linux /
//! Android differences in one place and makes the core testable.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{ConvError, Result};
use crate::runtime::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OsKind {
    Windows,
    Linux,
    Android,
    MacOs,
    Ios,
    Other,
}

impl OsKind {
    pub fn current() -> Self {
        if cfg!(target_os = "android") {
            Self::Android
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "ios") {
            Self::Ios
        } else {
            Self::Other
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Android => "android",
            Self::MacOs => "macos",
            Self::Ios => "ios",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformInfo {
    pub os: OsKind,
    pub arch: String,
    /// `false` where spawning bundled executables is not practical (Android):
    /// engines must use native libraries through FFI there.
    pub supports_process_spawn: bool,
    pub cpu_count: usize,
}

impl PlatformInfo {
    pub fn detect() -> Self {
        let os = OsKind::current();
        Self {
            os,
            arch: std::env::consts::ARCH.to_string(),
            supports_process_spawn: !matches!(os, OsKind::Android | OsKind::Ios),
            cpu_count: thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        }
    }
}

/// Directories provided by the host (Dart resolves them with `path_provider`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformPaths {
    pub app_data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub temp_dir: PathBuf,
    pub log_dir: PathBuf,
    /// Extra directories searched for external tools before `PATH`
    /// (e.g. executables bundled next to the application).
    pub bin_dirs: Vec<PathBuf>,
}

impl PlatformPaths {
    /// Convenience layout under a single root (tests, CLI tools).
    pub fn under(root: &Path) -> Self {
        Self {
            app_data_dir: root.join("data"),
            cache_dir: root.join("cache"),
            temp_dir: root.join("tmp"),
            log_dir: root.join("logs"),
            bin_dirs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProcessSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub working_dir: Option<PathBuf>,
    pub timeout: Option<Duration>,
}

impl ProcessSpec {
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
}

#[derive(Debug, Clone)]
pub struct ProcessOutput {
    pub exit_code: Option<i32>,
    pub success: bool,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub trait PlatformAdapter: Send + Sync {
    fn info(&self) -> &PlatformInfo;
    fn paths(&self) -> &PlatformPaths;

    /// Creates a unique directory under `paths().temp_dir`.
    fn create_temp_dir(&self, prefix: &str) -> Result<PathBuf> {
        let safe: String = prefix
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .take(48)
            .collect();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = self
            .paths()
            .temp_dir
            .join(format!("{safe}-{}-{nanos}-{n}", std::process::id()));
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    fn remove_dir_all(&self, path: &Path) -> Result<()> {
        match fs::remove_dir_all(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Moves a file, falling back to copy+delete across filesystems.
    fn move_file(&self, from: &Path, to: &Path) -> Result<()> {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        if fs::rename(from, to).is_err() {
            fs::copy(from, to)?;
            fs::remove_file(from)?;
        }
        Ok(())
    }

    /// Looks for an executable in `bin_dirs`, then in `PATH`.
    fn find_executable(&self, name: &str) -> Option<PathBuf> {
        let mut dirs = self.paths().bin_dirs.clone();
        if let Some(path) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path));
        }
        let candidates: Vec<String> = if cfg!(windows) {
            vec![format!("{name}.exe"), format!("{name}.cmd"), name.to_string()]
        } else {
            vec![name.to_string()]
        };
        for dir in dirs {
            for candidate in &candidates {
                let full = dir.join(candidate);
                if full.is_file() {
                    return Some(full);
                }
            }
        }
        None
    }

    /// Runs an external process, honouring timeout and cancellation.
    fn run_process(&self, spec: &ProcessSpec, cancel: &CancellationToken) -> Result<ProcessOutput> {
        self.run_process_streaming(spec, cancel, None)
    }

    /// Like [`run_process`](Self::run_process), but every line written to stdout is
    /// passed to `on_line` while the process runs (lines end with `\n` or `\r`,
    /// so carriage-return progress bars are delivered too).
    fn run_process_streaming(
        &self,
        spec: &ProcessSpec,
        cancel: &CancellationToken,
        on_line: Option<&LineSink<'_>>,
    ) -> Result<ProcessOutput> {
        if !self.info().supports_process_spawn {
            return Err(ConvError::Platform(
                "spawning processes is not supported on this platform".into(),
            ));
        }
        run_process_impl(spec, cancel, on_line)
    }
}

/// Callback receiving lines of process output.
pub type LineSink<'a> = dyn Fn(&str) + Send + Sync + 'a;

/// Upper bound of captured output per stream (the oldest half is dropped on overflow).
const MAX_CAPTURE: usize = 2 * 1024 * 1024;

fn read_lines<R: Read>(pipe: Option<R>, on_line: Option<&LineSink<'_>>) -> String {
    let Some(mut pipe) = pipe else {
        return String::new();
    };
    let mut captured: Vec<u8> = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    let mut buf = [0u8; 4096];
    let emit = |line: &mut Vec<u8>| {
        if !line.is_empty() {
            if let Some(cb) = on_line {
                cb(&String::from_utf8_lossy(line));
            }
            line.clear();
        }
    };
    loop {
        match pipe.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                for &b in &buf[..n] {
                    captured.push(b);
                    if b == b'\n' || b == b'\r' {
                        emit(&mut line);
                    } else {
                        line.push(b);
                    }
                }
                if captured.len() > MAX_CAPTURE {
                    captured.drain(..MAX_CAPTURE / 2);
                }
            }
        }
    }
    emit(&mut line);
    String::from_utf8_lossy(&captured).into_owned()
}

fn run_process_impl(
    spec: &ProcessSpec,
    cancel: &CancellationToken,
    on_line: Option<&LineSink<'_>>,
) -> Result<ProcessOutput> {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    if let Some(dir) = &spec.working_dir {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| ConvError::Platform(format!("failed to spawn '{}': {e}", spec.program)))?;

    let out_pipe = child.stdout.take();
    let err_pipe = child.stderr.take();

    // Pipes are drained on helper threads (no deadlocks on large output);
    // scoped threads let the line callback borrow from the caller.
    thread::scope(|scope| -> Result<ProcessOutput> {
        let out_thread = scope.spawn(move || read_lines(out_pipe, on_line));
        let err_thread = scope.spawn(move || read_lines(err_pipe, None));

        let started = Instant::now();
        let mut cancelled = false;
        let mut timed_out = false;
        let status;
        loop {
            if cancel.is_cancelled() {
                let _ = child.kill();
                status = child.wait().ok();
                cancelled = true;
                break;
            }
            match child.try_wait() {
                Ok(Some(s)) => {
                    status = Some(s);
                    break;
                }
                Ok(None) => {}
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(e.into());
                }
            }
            if let Some(limit) = spec.timeout {
                if started.elapsed() > limit {
                    let _ = child.kill();
                    status = child.wait().ok();
                    timed_out = true;
                    break;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }

        let stdout = out_thread.join().unwrap_or_default();
        let stderr = err_thread.join().unwrap_or_default();

        if cancelled {
            return Err(ConvError::Cancelled);
        }
        Ok(ProcessOutput {
            exit_code: status.and_then(|s| s.code()),
            success: status.map(|s| s.success()).unwrap_or(false) && !timed_out,
            timed_out,
            stdout,
            stderr,
        })
    })
}

/// Default adapter backed by `std` (Windows, Linux, Android).
pub struct NativePlatform {
    info: PlatformInfo,
    paths: PlatformPaths,
}

impl NativePlatform {
    /// Creates all directories from `paths`.
    pub fn new(paths: PlatformPaths) -> Result<Self> {
        for dir in [&paths.app_data_dir, &paths.cache_dir, &paths.temp_dir, &paths.log_dir] {
            fs::create_dir_all(dir)?;
        }
        Ok(Self {
            info: PlatformInfo::detect(),
            paths,
        })
    }
}

impl PlatformAdapter for NativePlatform {
    fn info(&self) -> &PlatformInfo {
        &self.info
    }
    fn paths(&self) -> &PlatformPaths {
        &self.paths
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn platform() -> (tempfile::TempDir, NativePlatform) {
        let tmp = tempfile::tempdir().unwrap();
        let p = NativePlatform::new(PlatformPaths::under(tmp.path())).unwrap();
        (tmp, p)
    }

    #[test]
    fn temp_dirs_are_unique_and_removable() {
        let (_tmp, p) = platform();
        let a = p.create_temp_dir("job/1").unwrap();
        let b = p.create_temp_dir("job/1").unwrap();
        assert_ne!(a, b);
        assert!(a.is_dir());
        p.remove_dir_all(&a).unwrap();
        assert!(!a.exists());
        p.remove_dir_all(&a).unwrap(); // idempotent
    }

    #[test]
    fn move_file_works() {
        let (tmp, p) = platform();
        let src = tmp.path().join("a.txt");
        fs::write(&src, b"hi").unwrap();
        let dst = tmp.path().join("sub/b.txt");
        p.move_file(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"hi");
    }

    #[cfg(unix)]
    #[test]
    fn runs_process_and_captures_output() {
        let (_tmp, p) = platform();
        let spec = ProcessSpec::new("sh").args(["-c", "echo hello"]);
        let out = p.run_process(&spec, &CancellationToken::new()).unwrap();
        assert!(out.success);
        assert_eq!(out.stdout.trim(), "hello");
    }

    #[cfg(unix)]
    #[test]
    fn streams_lines_including_carriage_returns() {
        use std::sync::Mutex;
        let (_tmp, p) = platform();
        let seen = Mutex::new(Vec::<String>::new());
        let sink = |l: &str| seen.lock().unwrap().push(l.to_string());
        let spec = ProcessSpec::new("sh").args(["-c", "printf 'a\\rb\\nc'"]);
        let out = p
            .run_process_streaming(&spec, &CancellationToken::new(), Some(&sink))
            .unwrap();
        assert!(out.success);
        assert_eq!(*seen.lock().unwrap(), vec!["a", "b", "c"]);
    }

    #[cfg(unix)]
    #[test]
    fn process_timeout_is_reported() {
        let (_tmp, p) = platform();
        let spec = ProcessSpec::new("sh")
            .args(["-c", "sleep 5"])
            .timeout(Duration::from_millis(100));
        let out = p.run_process(&spec, &CancellationToken::new()).unwrap();
        assert!(out.timed_out);
        assert!(!out.success);
    }
}
