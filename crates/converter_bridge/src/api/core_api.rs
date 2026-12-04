//! Functions exported to Dart. Blocking functions run on FRB's worker pool.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use converter_core::engine::builtin::register_builtin;
use converter_core::engine::external::register_external;
use converter_core::engine::EngineRegistry;
use converter_core::format::FormatId;
use converter_core::logging::{self, LogConfig};
use converter_core::platform::{NativePlatform, PlatformAdapter};
use converter_core::runtime::CancellationToken;
use converter_core::ConverterCore;
use flutter_rust_bridge::frb;

use crate::api::types::*;
use crate::convert::{engine_infos, request_from_dto};
use crate::frb_generated::StreamSink;

static CORE: OnceLock<Arc<ConverterCore>> = OnceLock::new();
static CANCEL_TOKENS: Mutex<BTreeMap<String, CancellationToken>> = Mutex::new(BTreeMap::new());

fn core() -> Result<Arc<ConverterCore>, BridgeError> {
    CORE.get()
        .cloned()
        .ok_or_else(|| BridgeError::new("not_initialized", "call initCore() first"))
}

#[frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}

/// Starts Rust logging. Entries are delivered through the returned Dart stream.
/// Safe to call repeatedly (hot restart): later calls are no-ops.
pub fn init_logging(config: LogConfigDto, sink: StreamSink<LogEntryDto>) -> Result<(), BridgeError> {
    let cfg = LogConfig {
        level: config.level.into(),
        log_dir: config.log_dir.map(Into::into),
        console: config.console,
    };
    let callback: logging::LogCallback = Arc::new(move |entry| {
        let _ = sink.add(entry.into());
    });
    logging::init(&cfg, Some(callback))?;
    Ok(())
}

/// Creates the global `ConverterCore`. Idempotent.
pub fn init_core(config: PlatformConfigDto) -> Result<PlatformInfoDto, BridgeError> {
    if let Some(existing) = CORE.get() {
        return Ok(existing.platform().info().into());
    }
    let platform: Arc<dyn PlatformAdapter> = Arc::new(NativePlatform::new(config.into())?);

    let mut engines = EngineRegistry::new();
    register_builtin(&mut engines)?;
    // FFmpeg, libvips, 7-Zip, PDF tools: discovered at runtime, they report
    // themselves as unavailable when the tool is not installed.
    register_external(&mut engines, platform.clone())?;

    let core = Arc::new(ConverterCore::new(platform, engines));
    let info: PlatformInfoDto = core.platform().info().into();
    let _ = CORE.set(core);
    Ok(info)
}

#[frb(sync)]
pub fn list_formats() -> Result<Vec<FormatInfoDto>, BridgeError> {
    Ok(core()?.formats().list().map(Into::into).collect())
}

#[frb(sync)]
pub fn list_engines() -> Result<Vec<EngineInfoDto>, BridgeError> {
    let core = core()?;
    Ok(engine_infos(core.engines(), core.platform().as_ref()))
}

/// Forgets cached tool lookups and returns the refreshed engine list
/// (call after the user installed FFmpeg, 7-Zip, ...).
pub fn refresh_engines() -> Result<Vec<EngineInfoDto>, BridgeError> {
    let core = core()?;
    core.engines().refresh_all();
    Ok(engine_infos(core.engines(), core.platform().as_ref()))
}

/// Renders a preview image. `output_base` is the target path *without* extension;
/// the core appends `.png` or `.jpg` and returns the final path.
pub fn generate_thumbnail(
    input: String,
    output_base: String,
    max_size: u32,
    source_format: Option<String>,
) -> Result<ThumbnailResultDto, BridgeError> {
    let core = core()?;
    let source = match source_format {
        Some(s) => Some(core.formats().resolve(&s)?),
        None => None,
    };
    let result = core.thumbnail(
        Path::new(&input),
        Path::new(&output_base),
        max_size,
        source.as_ref(),
        &CancellationToken::new(),
    )?;
    Ok(result.into())
}

/// Format ids for which a preview can be generated right now.
#[frb(sync)]
pub fn list_thumbnail_formats() -> Result<Vec<String>, BridgeError> {
    Ok(core()?.thumbnail_formats().into_iter().map(|f| f.to_string()).collect())
}

/// Quality presets (`options["quality_preset"] = id`), one entry per format category.
#[frb(sync)]
pub fn list_presets() -> Vec<PresetDto> {
    converter_core::presets::presets().iter().map(Into::into).collect()
}

pub fn detect_format(path: String) -> Result<DetectionResultDto, BridgeError> {
    Ok(core()?.detect(Path::new(&path))?.into())
}

pub fn plan_conversion(
    source: String,
    target: String,
    options: PlannerOptionsDto,
) -> Result<ConversionPlanDto, BridgeError> {
    let core = core()?;
    let from = core.formats().resolve(&source)?;
    let to = core.formats().resolve(&target)?;
    let plan = core.plan(&from, &to, &options.into())?;
    Ok((&plan).into())
}

/// Formats reachable from `source` through the currently available engines.
pub fn reachable_targets(source: String, options: PlannerOptionsDto) -> Result<Vec<String>, BridgeError> {
    let core = core()?;
    let from: FormatId = core.formats().resolve(&source)?;
    Ok(core
        .planner()
        .reachable_targets(&from, &options.into())
        .into_iter()
        .map(|f| f.to_string())
        .collect())
}

/// Runs a conversion. Progress events and the final `Completed` event arrive on the
/// returned Dart stream; the stream closes when the function returns.
pub fn convert(request: ConversionRequestDto, events: StreamSink<ConversionEventDto>) -> Result<(), BridgeError> {
    let core = core()?;
    let req = request_from_dto(request, core.formats())?;
    let id = req.id.clone();

    let token = CancellationToken::new();
    CANCEL_TOKENS
        .lock()
        .map_err(|_| BridgeError::new("internal", "cancel registry poisoned"))?
        .insert(id.clone(), token.clone());

    let reporter = |fraction: f32, message: Option<&str>| {
        let _ = events.add(ConversionEventDto {
            kind: ConversionEventKind::Progress,
            request_id: id.clone(),
            fraction: fraction as f64,
            message: message.map(str::to_owned),
            result: None,
        });
    };

    let result = core.convert(&req, &reporter, &token);

    if let Ok(mut tokens) = CANCEL_TOKENS.lock() {
        tokens.remove(&id);
    }
    let _ = events.add(ConversionEventDto {
        kind: ConversionEventKind::Completed,
        request_id: id,
        fraction: 1.0,
        message: None,
        result: Some(result.into()),
    });
    Ok(())
}

/// Requests cancellation of a running conversion. Returns `true` if it was running.
#[frb(sync)]
pub fn cancel_conversion(request_id: String) -> bool {
    match CANCEL_TOKENS.lock() {
        Ok(tokens) => match tokens.get(&request_id) {
            Some(token) => {
                token.cancel();
                true
            }
            None => false,
        },
        Err(_) => false,
    }
}
