//! Mapping between `converter_core` types and bridge DTOs.

use std::path::PathBuf;

use converter_core::engine::{EngineAvailability, EngineRegistry};
use converter_core::error::ConvError;
use converter_core::format::{Confidence, DetectionMethod, DetectionResult, FormatInfo, FormatRegistry};
use converter_core::logging::{LogEntry, LogLevel};
use converter_core::planner::{ConversionPlan, PlannerOptions};
use converter_core::platform::{PlatformInfo, PlatformPaths};
use converter_core::presets::QualityPreset;
use converter_core::request::{ConversionRequest, ConversionResult, ConversionStatus};
use converter_core::ThumbnailResult;

use crate::api::types::*;

impl BridgeError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl From<ConvError> for BridgeError {
    fn from(e: ConvError) -> Self {
        BridgeError::new(e.code(), e.to_string())
    }
}

impl From<PlatformConfigDto> for PlatformPaths {
    fn from(c: PlatformConfigDto) -> Self {
        PlatformPaths {
            app_data_dir: c.app_data_dir.into(),
            cache_dir: c.cache_dir.into(),
            temp_dir: c.temp_dir.into(),
            log_dir: c.log_dir.into(),
            bin_dirs: c.bin_dirs.into_iter().map(PathBuf::from).collect(),
        }
    }
}

impl From<&PlatformInfo> for PlatformInfoDto {
    fn from(i: &PlatformInfo) -> Self {
        Self {
            os: i.os.as_str().to_string(),
            arch: i.arch.clone(),
            supports_process_spawn: i.supports_process_spawn,
            cpu_count: i.cpu_count as u32,
        }
    }
}

impl From<LogLevelDto> for LogLevel {
    fn from(l: LogLevelDto) -> Self {
        match l {
            LogLevelDto::Trace => LogLevel::Trace,
            LogLevelDto::Debug => LogLevel::Debug,
            LogLevelDto::Info => LogLevel::Info,
            LogLevelDto::Warn => LogLevel::Warn,
            LogLevelDto::Error => LogLevel::Error,
        }
    }
}

impl From<LogLevel> for LogLevelDto {
    fn from(l: LogLevel) -> Self {
        match l {
            LogLevel::Trace => LogLevelDto::Trace,
            LogLevel::Debug => LogLevelDto::Debug,
            LogLevel::Info => LogLevelDto::Info,
            LogLevel::Warn => LogLevelDto::Warn,
            LogLevel::Error => LogLevelDto::Error,
        }
    }
}

impl From<LogEntry> for LogEntryDto {
    fn from(e: LogEntry) -> Self {
        Self {
            timestamp_ms: e.timestamp_ms,
            level: e.level.into(),
            target: e.target,
            message: e.message,
        }
    }
}

impl From<&FormatInfo> for FormatInfoDto {
    fn from(f: &FormatInfo) -> Self {
        Self {
            id: f.id.to_string(),
            name: f.name.clone(),
            category: f.category.as_str().to_string(),
            extensions: f.extensions.clone(),
            mime_types: f.mime_types.clone(),
        }
    }
}

impl From<DetectionResult> for DetectionResultDto {
    fn from(r: DetectionResult) -> Self {
        Self {
            format: r.format.to_string(),
            confidence: match r.confidence {
                Confidence::Low => "low",
                Confidence::Medium => "medium",
                Confidence::High => "high",
            }
            .to_string(),
            method: match r.method {
                DetectionMethod::MagicBytes => "magic_bytes",
                DetectionMethod::Container => "container",
                DetectionMethod::TextHeuristic => "text_heuristic",
                DetectionMethod::Extension => "extension",
            }
            .to_string(),
            mime_type: r.mime_type,
        }
    }
}

impl From<PlannerOptionsDto> for PlannerOptions {
    fn from(o: PlannerOptionsDto) -> Self {
        Self {
            max_steps: o.max_steps as usize,
            allow_lossy: o.allow_lossy,
            preferred_engine: o.preferred_engine,
            excluded_engines: o.excluded_engines,
        }
    }
}

impl From<&ConversionPlan> for ConversionPlanDto {
    fn from(p: &ConversionPlan) -> Self {
        Self {
            source: p.source.to_string(),
            target: p.target.to_string(),
            steps: p
                .steps
                .iter()
                .map(|s| PlanStepDto {
                    engine_id: s.engine_id.clone(),
                    from: s.from.to_string(),
                    to: s.to.to_string(),
                    cost: s.cost,
                    lossy: s.lossy,
                })
                .collect(),
            total_cost: p.total_cost,
            json: p.to_json(),
        }
    }
}

pub fn request_from_dto(dto: ConversionRequestDto, formats: &FormatRegistry) -> Result<ConversionRequest, ConvError> {
    let source_format = match dto.source_format {
        Some(s) => Some(formats.resolve(&s)?),
        None => None,
    };
    Ok(ConversionRequest {
        id: dto.id,
        input_path: dto.input_path.into(),
        output_path: dto.output_path.into(),
        source_format,
        target_format: formats.resolve(&dto.target_format)?,
        options: dto.options.into_iter().collect(),
        planner: dto.planner.into(),
        overwrite: dto.overwrite,
    })
}

impl From<ConversionResult> for ConversionResultDto {
    fn from(r: ConversionResult) -> Self {
        Self {
            request_id: r.request_id,
            status: match r.status {
                ConversionStatus::Succeeded => ConversionStatusDto::Succeeded,
                ConversionStatus::Failed => ConversionStatusDto::Failed,
                ConversionStatus::Cancelled => ConversionStatusDto::Cancelled,
            },
            output_path: r.output_path.map(|p| p.to_string_lossy().into_owned()),
            source_format: r.source_format.map(|f| f.to_string()),
            plan: r.plan.as_ref().map(ConversionPlanDto::from),
            steps: r
                .steps
                .into_iter()
                .map(|s| StepResultDto {
                    engine_id: s.engine_id,
                    from: s.from.to_string(),
                    to: s.to.to_string(),
                    duration_ms: s.duration_ms as i64,
                    warnings: s.warnings,
                })
                .collect(),
            duration_ms: r.duration_ms as i64,
            error_code: r.error.as_ref().map(|e| e.code.clone()),
            error_engine_id: r.error.as_ref().and_then(|e| e.engine_id.clone()),
            error_message: r.error.map(|e| e.message),
        }
    }
}

pub fn engine_infos(engines: &EngineRegistry, platform: &dyn converter_core::platform::PlatformAdapter) -> Vec<EngineInfoDto> {
    engines
        .engines()
        .map(|engine| {
            let d = engine.descriptor();
            let (available, reason) = match engine.availability(platform) {
                EngineAvailability::Available => (true, None),
                EngineAvailability::Unavailable(r) => (false, Some(r)),
            };
            EngineInfoDto {
                id: d.id,
                name: d.name,
                version: d.version,
                kind: d.kind.as_str().to_string(),
                available,
                unavailable_reason: reason,
                operations: engine
                    .operations()
                    .into_iter()
                    .map(|o| OperationDto {
                        format: o.format.to_string(),
                        name: o.name,
                        description: o.description,
                        cost: o.cost,
                    })
                    .collect(),
                capabilities: engine
                    .capabilities()
                    .into_iter()
                    .map(|c| CapabilityDto {
                        from: c.from.to_string(),
                        to: c.to.to_string(),
                        cost: c.cost,
                        lossy: c.lossy,
                    })
                    .collect(),
            }
        })
        .collect()
}

impl From<ThumbnailResult> for ThumbnailResultDto {
    fn from(r: ThumbnailResult) -> Self {
        Self {
            output_path: r.output.to_string_lossy().into_owned(),
            engine_id: r.engine_id,
            format: r.format.to_string(),
        }
    }
}

impl From<&QualityPreset> for PresetDto {
    fn from(p: &QualityPreset) -> Self {
        Self {
            id: p.id.to_string(),
            name: p.name.to_string(),
            description: p.description.to_string(),
            category: p.category.as_str().to_string(),
            options: p.options.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        }
    }
}
