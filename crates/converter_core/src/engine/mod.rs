//! Conversion Engine API.
//!
//! An *engine* is an adapter around a concrete conversion technology
//! (FFmpeg, ImageMagick, LibreOffice, Pandoc, 7-Zip, a native library, ...).
//! It advertises [`Capability`] edges (`from -> to`) and implements
//! [`ConversionEngine::convert`] for exactly one hop. Multi-hop routes are
//! built by the planner and executed by the pipeline.

pub mod builtin;
pub mod external;
mod registry;
pub mod tools;

pub use registry::{ConversionEdge, EngineRegistry};

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::format::FormatId;
use crate::platform::PlatformAdapter;
use crate::runtime::{CancellationToken, ProgressSink};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineKind {
    /// Implemented in Rust inside this crate.
    Builtin,
    /// Wraps an external executable (spawned through the platform adapter).
    External,
    /// Wraps a native library through FFI.
    Native,
}

impl EngineKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::External => "external",
            Self::Native => "native",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineDescriptor {
    /// Stable unique id, e.g. `"ffmpeg"`.
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub kind: EngineKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineAvailability {
    Available,
    Unavailable(String),
}

impl EngineAvailability {
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available)
    }
}

/// A single supported conversion `from -> to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capability {
    pub from: FormatId,
    pub to: FormatId,
    /// Relative cost, lower is better (e.g. 1 = trivial, 50 = heavy transcode).
    pub cost: u32,
    /// `true` if the conversion loses information.
    pub lossy: bool,
}

impl Capability {
    pub fn new(from: impl Into<FormatId>, to: impl Into<FormatId>, cost: u32) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            cost,
            lossy: false,
        }
    }

    pub fn lossy(mut self) -> Self {
        self.lossy = true;
        self
    }
}

/// A same-format operation an engine can perform (e.g. PDF `rotate`, `merge`).
///
/// Requested by passing `operation=<name>` in the request options; the target
/// format must then equal the source format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationCapability {
    pub format: FormatId,
    pub name: String,
    /// Human-readable summary including the option keys the operation reads.
    pub description: String,
    pub cost: u32,
}

/// A format an engine can render a preview image for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThumbnailCapability {
    pub format: FormatId,
    /// Relative cost, lower is tried first.
    pub cost: u32,
}

impl ThumbnailCapability {
    pub fn new(format: impl Into<FormatId>, cost: u32) -> Self {
        Self {
            format: format.into(),
            cost,
        }
    }
}

/// Request for a preview image of the first page / a representative frame.
#[derive(Debug, Clone)]
pub struct ThumbnailJob {
    pub input: PathBuf,
    /// The engine must write exactly here; the extension (`png` / `jpg`) tells the format.
    pub output: PathBuf,
    pub from: FormatId,
    /// Longest side in pixels. Images are never upscaled.
    pub max_size: u32,
}

/// One conversion hop handed to an engine.
#[derive(Debug, Clone)]
pub struct EngineJob {
    pub input: PathBuf,
    /// The engine must write its result exactly here.
    pub output: PathBuf,
    pub from: FormatId,
    pub to: FormatId,
    /// `Some(name)` for same-format operations (see [`OperationCapability`]).
    pub operation: Option<String>,
    /// Free-form options from the request (quality, bitrate, ...).
    pub options: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct EngineOutput {
    pub output: PathBuf,
    pub bytes_written: u64,
    pub warnings: Vec<String>,
}

/// Everything an engine may use while converting.
pub struct EngineContext<'a> {
    pub platform: &'a dyn PlatformAdapter,
    pub progress: &'a dyn ProgressSink,
    pub cancel: &'a CancellationToken,
    /// Scratch directory owned by the current conversion (cleaned up afterwards).
    pub temp_dir: PathBuf,
}

pub trait ConversionEngine: Send + Sync {
    fn descriptor(&self) -> EngineDescriptor;

    /// All `from -> to` hops this engine can perform.
    fn capabilities(&self) -> Vec<Capability>;

    /// Same-format operations (default: none).
    fn operations(&self) -> Vec<OperationCapability> {
        Vec::new()
    }

    /// Formats this engine can render previews for (default: none).
    fn thumbnail_formats(&self) -> Vec<ThumbnailCapability> {
        Vec::new()
    }

    /// Renders a preview (see [`ThumbnailJob`]).
    fn thumbnail(&self, job: &ThumbnailJob, _ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        Err(crate::error::ConvError::UnsupportedOperation {
            format: job.from.to_string(),
            operation: "thumbnail".into(),
        })
    }

    /// Forget cached tool lookups (called after the user installed a tool).
    fn refresh(&self) {}

    /// Cheap check whether the engine can run now (tool found, library loaded).
    /// Implementations should cache expensive probes.
    fn availability(&self, _platform: &dyn PlatformAdapter) -> EngineAvailability {
        EngineAvailability::Available
    }

    /// Performs one hop. Must poll `ctx.cancel` and report `ctx.progress`.
    fn convert(&self, job: &EngineJob, ctx: &EngineContext<'_>) -> Result<EngineOutput>;
}
