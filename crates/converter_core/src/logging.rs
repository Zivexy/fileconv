//! Logging built on `tracing`.
//!
//! Sinks (all optional): stderr, a log file (rotated on startup), and a callback
//! that receives structured [`LogEntry`] values (the bridge forwards them to Dart).

use std::fmt;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt as tfmt;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;

use crate::error::Result;

pub const LOG_FILE_NAME: &str = "converter-core.log";
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    fn to_filter(self) -> LevelFilter {
        match self {
            Self::Trace => LevelFilter::TRACE,
            Self::Debug => LevelFilter::DEBUG,
            Self::Info => LevelFilter::INFO,
            Self::Warn => LevelFilter::WARN,
            Self::Error => LevelFilter::ERROR,
        }
    }

    fn from_tracing(level: &Level) -> Self {
        if *level == Level::ERROR {
            Self::Error
        } else if *level == Level::WARN {
            Self::Warn
        } else if *level == Level::INFO {
            Self::Info
        } else if *level == Level::DEBUG {
            Self::Debug
        } else {
            Self::Trace
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub timestamp_ms: i64,
    pub level: LogLevel,
    pub target: String,
    pub message: String,
}

pub type LogCallback = Arc<dyn Fn(LogEntry) + Send + Sync>;

#[derive(Debug, Clone)]
pub struct LogConfig {
    pub level: LogLevel,
    /// When set, logs are appended to `<log_dir>/converter-core.log`.
    pub log_dir: Option<PathBuf>,
    pub console: bool,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: LogLevel::Info,
            log_dir: None,
            console: true,
        }
    }
}

/// Installs the global subscriber. Returns `Ok(false)` if one is already installed
/// (e.g. after a Flutter hot restart), in which case nothing changes.
pub fn init(config: &LogConfig, callback: Option<LogCallback>) -> Result<bool> {
    let console = config
        .console
        .then(|| tfmt::layer().with_writer(std::io::stderr).with_target(true));

    let file = match &config.log_dir {
        Some(dir) => {
            fs::create_dir_all(dir)?;
            let path = dir.join(LOG_FILE_NAME);
            rotate_if_needed(&path);
            let f = OpenOptions::new().create(true).append(true).open(&path)?;
            Some(tfmt::layer().with_ansi(false).with_writer(Mutex::new(f)))
        }
        None => None,
    };

    let cb = callback.map(|sink| CallbackLayer { sink });

    let installed = tracing_subscriber::registry()
        .with(config.level.to_filter())
        .with(console)
        .with(file)
        .with(cb)
        .try_init()
        .is_ok();
    Ok(installed)
}

fn rotate_if_needed(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > MAX_LOG_BYTES {
            let _ = fs::rename(path, path.with_extension("log.1"));
        }
    }
}

struct CallbackLayer {
    sink: LogCallback,
}

#[derive(Default)]
struct EventVisitor {
    message: String,
    fields: Vec<String>,
}

impl Visit for EventVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            self.fields.push(format!("{}={:?}", field.name(), value));
        }
    }
}

impl<S: Subscriber> Layer<S> for CallbackLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let mut visitor = EventVisitor::default();
        event.record(&mut visitor);
        let mut message = visitor.message;
        if !visitor.fields.is_empty() {
            if !message.is_empty() {
                message.push(' ');
            }
            message.push_str(&visitor.fields.join(" "));
        }
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        (self.sink)(LogEntry {
            timestamp_ms,
            level: LogLevel::from_tracing(meta.level()),
            target: meta.target().to_string(),
            message,
        });
    }
}
