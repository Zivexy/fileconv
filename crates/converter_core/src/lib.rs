//! Conversion Core (see the architecture diagram).
//!
//! Layering inside this crate:
//! * [`converter`]  – facade that wires everything together (pipeline execution)
//! * [`planner`]    – conversion graph + shortest-path planning
//! * [`engine`]     – engine API (`ConversionEngine`) and `EngineRegistry`
//! * [`format`]     – `FormatRegistry` and `FormatDetector`
//! * [`platform`]   – Platform Abstraction Layer (fs, processes, temp storage)
//! * [`logging`]    – tracing setup with an optional callback sink (used by the bridge)

pub mod converter;
pub mod engine;
pub mod error;
pub mod format;
pub mod logging;
pub mod planner;
pub mod platform;
pub mod presets;
pub mod request;
pub mod runtime;

pub use converter::ConverterCore;
pub use error::{ConvError, Result};
pub use format::{FormatCategory, FormatDetector, FormatId, FormatInfo, FormatRegistry};
pub use converter::ThumbnailResult;
pub use request::{ConversionRequest, ConversionResult, ConversionStatus};
