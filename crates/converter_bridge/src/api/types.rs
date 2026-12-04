//! DTOs exposed to Dart. Paths are plain strings, formats are canonical ids.

use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct BridgeError {
    pub code: String,
    pub message: String,
}

// ---------- platform ----------

pub struct PlatformConfigDto {
    pub app_data_dir: String,
    pub cache_dir: String,
    pub temp_dir: String,
    pub log_dir: String,
    pub bin_dirs: Vec<String>,
}

pub struct PlatformInfoDto {
    pub os: String,
    pub arch: String,
    pub supports_process_spawn: bool,
    pub cpu_count: u32,
}

// ---------- logging ----------

pub enum LogLevelDto {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

pub struct LogConfigDto {
    pub level: LogLevelDto,
    /// Optional: also write `converter-core.log` into this directory.
    pub log_dir: Option<String>,
    pub console: bool,
}

pub struct LogEntryDto {
    pub timestamp_ms: i64,
    pub level: LogLevelDto,
    pub target: String,
    pub message: String,
}

// ---------- formats ----------

pub struct FormatInfoDto {
    pub id: String,
    pub name: String,
    pub category: String,
    pub extensions: Vec<String>,
    pub mime_types: Vec<String>,
}

pub struct DetectionResultDto {
    pub format: String,
    /// "low" | "medium" | "high"
    pub confidence: String,
    /// "magic_bytes" | "container" | "text_heuristic" | "extension"
    pub method: String,
    pub mime_type: Option<String>,
}

// ---------- engines ----------

pub struct CapabilityDto {
    pub from: String,
    pub to: String,
    pub cost: u32,
    pub lossy: bool,
}

pub struct OperationDto {
    pub format: String,
    pub name: String,
    pub description: String,
    pub cost: u32,
}

pub struct EngineInfoDto {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    /// "builtin" | "external" | "native"
    pub kind: String,
    pub available: bool,
    pub unavailable_reason: Option<String>,
    pub capabilities: Vec<CapabilityDto>,
    pub operations: Vec<OperationDto>,
}

// ---------- planning ----------

pub struct PlannerOptionsDto {
    pub max_steps: u32,
    pub allow_lossy: bool,
    pub preferred_engine: Option<String>,
    pub excluded_engines: Vec<String>,
}

pub struct PlanStepDto {
    pub engine_id: String,
    pub from: String,
    pub to: String,
    pub cost: u32,
    pub lossy: bool,
}

pub struct ConversionPlanDto {
    pub source: String,
    pub target: String,
    pub steps: Vec<PlanStepDto>,
    pub total_cost: u32,
    /// Serialized plan, convenient to persist in the task table.
    pub json: String,
}

// ---------- conversion ----------

pub struct ConversionRequestDto {
    pub id: String,
    pub input_path: String,
    pub output_path: String,
    /// Format id / extension / MIME. `None` = auto-detect.
    pub source_format: Option<String>,
    pub target_format: String,
    pub options: HashMap<String, String>,
    pub planner: PlannerOptionsDto,
    pub overwrite: bool,
}

pub enum ConversionStatusDto {
    Succeeded,
    Failed,
    Cancelled,
}

pub struct StepResultDto {
    pub engine_id: String,
    pub from: String,
    pub to: String,
    pub duration_ms: i64,
    pub warnings: Vec<String>,
}

pub struct ConversionResultDto {
    pub request_id: String,
    pub status: ConversionStatusDto,
    pub output_path: Option<String>,
    pub source_format: Option<String>,
    pub plan: Option<ConversionPlanDto>,
    pub steps: Vec<StepResultDto>,
    pub duration_ms: i64,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    /// Engine blamed for the failure (see retry-with-another-engine).
    pub error_engine_id: Option<String>,
}

pub enum ConversionEventKind {
    Progress,
    Completed,
}

/// One item of the stream returned by `convert`. Plain struct instead of a
/// data-carrying enum, so the generated Dart code needs no `freezed`.
pub struct ConversionEventDto {
    pub kind: ConversionEventKind,
    pub request_id: String,
    /// Valid for `Progress`.
    pub fraction: f64,
    pub message: Option<String>,
    /// Set for `Completed`.
    pub result: Option<ConversionResultDto>,
}

// ---------- previews ----------

pub struct ThumbnailResultDto {
    /// File written next to `output_base` (extension chosen by the core: png or jpg).
    pub output_path: String,
    pub engine_id: String,
    pub format: String,
}

// ---------- quality presets ----------

/// One preset for one format category (`image`, `video`, `audio`, `document`).
pub struct PresetDto {
    pub id: String,
    pub name: String,
    pub description: String,
    pub category: String,
    /// Engine options the preset expands to.
    pub options: HashMap<String, String>,
}
