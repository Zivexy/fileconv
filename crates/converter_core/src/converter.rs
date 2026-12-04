//! [`ConverterCore`]: facade tying detection, planning and execution together.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use tracing::{debug, info, warn};

use crate::engine::{EngineContext, EngineJob, EngineRegistry, ThumbnailJob};
use crate::error::{ConvError, Result};
use crate::format::{DetectionResult, FormatDetector, FormatId, FormatRegistry};
use crate::planner::{ConversionPlan, ConversionPlanner, PlannerOptions};
use crate::platform::PlatformAdapter;
use crate::request::{ConversionFailure, ConversionRequest, ConversionResult, ConversionStatus, StepResult};
use crate::runtime::{CancellationToken, NoProgress, ProgressSink};

pub struct ConverterCore {
    platform: Arc<dyn PlatformAdapter>,
    formats: Arc<FormatRegistry>,
    detector: FormatDetector,
    engines: Arc<EngineRegistry>,
    planner: ConversionPlanner,
}

#[derive(Default)]
struct RunState {
    source: Option<FormatId>,
    plan: Option<ConversionPlan>,
    steps: Vec<StepResult>,
}

impl ConverterCore {
    pub fn new(platform: Arc<dyn PlatformAdapter>, engines: EngineRegistry) -> Self {
        Self::with_formats(platform, FormatRegistry::with_builtin(), engines)
    }

    pub fn with_formats(platform: Arc<dyn PlatformAdapter>, formats: FormatRegistry, engines: EngineRegistry) -> Self {
        let formats = Arc::new(formats);
        let engines = Arc::new(engines);
        let detector = FormatDetector::new(formats.clone());
        let planner = ConversionPlanner::new(engines.clone(), platform.clone());
        Self {
            platform,
            formats,
            detector,
            engines,
            planner,
        }
    }

    pub fn platform(&self) -> &Arc<dyn PlatformAdapter> {
        &self.platform
    }
    pub fn formats(&self) -> &FormatRegistry {
        &self.formats
    }
    pub fn engines(&self) -> &EngineRegistry {
        &self.engines
    }
    pub fn planner(&self) -> &ConversionPlanner {
        &self.planner
    }

    pub fn detect(&self, path: &Path) -> Result<DetectionResult> {
        self.detector.detect_path(path)
    }

    pub fn plan(&self, from: &FormatId, to: &FormatId, options: &PlannerOptions) -> Result<ConversionPlan> {
        self.planner.plan(from, to, options)
    }

    /// Runs a request to completion. Never panics on conversion errors: they are
    /// reported through [`ConversionResult::status`] / [`ConversionResult::error`].
    pub fn convert(
        &self,
        request: &ConversionRequest,
        progress: &dyn ProgressSink,
        cancel: &CancellationToken,
    ) -> ConversionResult {
        let started = Instant::now();
        info!(request_id = %request.id, target = %request.target_format, "conversion started");

        let mut state = RunState::default();
        let outcome = self.run(request, progress, cancel, &mut state);

        let mut result = ConversionResult {
            request_id: request.id.clone(),
            status: ConversionStatus::Succeeded,
            output_path: None,
            source_format: state.source,
            plan: state.plan,
            steps: state.steps,
            duration_ms: started.elapsed().as_millis() as u64,
            error: None,
        };
        match outcome {
            Ok(path) => {
                progress.report(1.0, Some("done"));
                info!(request_id = %request.id, ms = result.duration_ms, "conversion succeeded");
                result.output_path = Some(path);
            }
            Err(ConvError::Cancelled) => {
                info!(request_id = %request.id, "conversion cancelled");
                result.status = ConversionStatus::Cancelled;
                result.error = Some(ConversionFailure::from(&ConvError::Cancelled));
            }
            Err(e) => {
                warn!(request_id = %request.id, error = %e, "conversion failed");
                result.status = ConversionStatus::Failed;
                result.error = Some(ConversionFailure::from(&e));
            }
        }
        result
    }

    /// Renders a preview image of `input` (first page / representative frame).
    ///
    /// `output_base` is the target path *without* extension; the extension
    /// (`png` or `jpg`) is chosen from the source format and appended. Engines are
    /// tried cheapest first until one succeeds.
    pub fn thumbnail(
        &self,
        input: &Path,
        output_base: &Path,
        max_size: u32,
        source: Option<&FormatId>,
        cancel: &CancellationToken,
    ) -> Result<ThumbnailResult> {
        if !(16..=4096).contains(&max_size) {
            return Err(ConvError::InvalidRequest("thumbnail size must be 16..=4096".into()));
        }
        if !input.is_file() {
            return Err(ConvError::InvalidRequest(format!("input file not found: {}", input.display())));
        }
        let format = match source {
            Some(f) => f.clone(),
            None => self.detector.detect_path(input)?.format,
        };
        let providers = self.engines.thumbnail_providers(self.platform.as_ref(), &format);
        if providers.is_empty() {
            return Err(ConvError::UnsupportedOperation {
                format: format.to_string(),
                operation: "thumbnail".into(),
            });
        }
        let ext = thumbnail_extension(format.as_str());
        let mut final_name = output_base.as_os_str().to_os_string();
        final_name.push(format!(".{ext}"));
        let final_path = PathBuf::from(final_name);

        let temp = TempDir::create(self.platform.as_ref(), "thumb")?;
        let mut last_error = None;
        for (engine_id, _) in providers {
            cancel.check()?;
            let engine = self.engines.get(&engine_id)?;
            let job = ThumbnailJob {
                input: input.to_path_buf(),
                output: temp.path().join(format!("thumb.{ext}")),
                from: format.clone(),
                max_size,
            };
            let ctx = EngineContext {
                platform: self.platform.as_ref(),
                progress: &NoProgress,
                cancel,
                temp_dir: temp.path().to_path_buf(),
            };
            match engine.thumbnail(&job, &ctx) {
                Ok(out) if out.output.is_file() => {
                    if final_path.exists() {
                        let _ = fs::remove_file(&final_path);
                    }
                    self.platform.move_file(&out.output, &final_path)?;
                    debug!(engine = %engine_id, format = %format, "thumbnail ready");
                    return Ok(ThumbnailResult {
                        output: final_path,
                        engine_id,
                        format,
                    });
                }
                Ok(_) => last_error = Some(ConvError::EngineFailed {
                    engine: engine_id.clone(),
                    message: "engine reported success but produced no file".into(),
                }),
                Err(ConvError::Cancelled) => return Err(ConvError::Cancelled),
                Err(e) => {
                    warn!(engine = %engine_id, error = %e, "thumbnail engine failed, trying next");
                    last_error = Some(e);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| ConvError::Internal("no thumbnail engine ran".into())))
    }

    /// Formats for which at least one available engine can render a preview.
    pub fn thumbnail_formats(&self) -> Vec<FormatId> {
        self.engines.thumbnail_formats(self.platform.as_ref())
    }

    fn run(
        &self,
        req: &ConversionRequest,
        progress: &dyn ProgressSink,
        cancel: &CancellationToken,
        state: &mut RunState,
    ) -> Result<PathBuf> {
        req.validate()?;
        cancel.check()?;

        let source = match &req.source_format {
            Some(f) => f.clone(),
            None => self.detector.detect_path(&req.input_path)?.format,
        };
        state.source = Some(source.clone());

        let operation = req.options.get("operation").filter(|o| !o.is_empty()).cloned();
        let plan = match &operation {
            Some(op) => {
                if req.target_format != source {
                    return Err(ConvError::InvalidRequest(format!(
                        "operation '{op}' keeps the format: target must be '{source}', got '{}'",
                        req.target_format
                    )));
                }
                self.planner.plan_operation(&source, op, &req.planner)?
            }
            None => self.planner.plan(&source, &req.target_format, &req.planner)?,
        };
        debug!(request_id = %req.id, steps = plan.steps.len(), cost = plan.total_cost, "plan ready");
        state.plan = Some(plan.clone());

        let temp = TempDir::create(self.platform.as_ref(), &req.id)?;
        let total = plan.steps.len();
        let mut current = req.input_path.clone();

        for (i, step) in plan.steps.iter().enumerate() {
            cancel.check()?;
            let engine = self.engines.get(&step.engine_id)?;
            let ext = self
                .formats
                .canonical_extension(&step.to)
                .unwrap_or_else(|| step.to.as_str());
            let out = temp.path().join(format!("step{i}.{ext}"));

            let scaled = ScaledProgress {
                inner: progress,
                base: i as f32 / total as f32,
                span: 1.0 / total as f32,
            };
            let ctx = EngineContext {
                platform: self.platform.as_ref(),
                progress: &scaled,
                cancel,
                temp_dir: temp.path().to_path_buf(),
            };
            let mut options = req.options.clone();
            if let Some(info) = self.formats.get(&step.to) {
                crate::presets::apply_preset(&mut options, info.category)?;
            }
            let job = EngineJob {
                input: current.clone(),
                output: out,
                from: step.from.clone(),
                to: step.to.clone(),
                operation: operation.clone(),
                options,
            };

            debug!(request_id = %req.id, engine = %step.engine_id, from = %step.from, to = %step.to, "step started");
            let t = Instant::now();
            let output = engine.convert(&job, &ctx)?;
            if !output.output.is_file() {
                return Err(ConvError::EngineFailed {
                    engine: step.engine_id.clone(),
                    message: "engine reported success but produced no output file".into(),
                });
            }
            state.steps.push(StepResult {
                engine_id: step.engine_id.clone(),
                from: step.from.clone(),
                to: step.to.clone(),
                duration_ms: t.elapsed().as_millis() as u64,
                warnings: output.warnings,
            });
            if i > 0 {
                let _ = fs::remove_file(&current); // previous intermediate file
            }
            current = output.output;
        }

        cancel.check()?;
        if req.overwrite && req.output_path.exists() {
            fs::remove_file(&req.output_path)?;
        }
        self.platform.move_file(&current, &req.output_path)?;
        Ok(req.output_path.clone())
    }
}

/// Result of [`ConverterCore::thumbnail`].
#[derive(Debug, Clone)]
pub struct ThumbnailResult {
    pub output: PathBuf,
    pub engine_id: String,
    pub format: FormatId,
}

/// Photos and video frames are stored as JPEG, everything else (documents,
/// graphics that may be transparent) as PNG.
pub fn thumbnail_extension(format: &str) -> &'static str {
    match format {
        "jpeg" | "heic" | "mp4" | "mkv" | "webm" | "avi" | "mov" => "jpg",
        _ => "png",
    }
}

/// Maps a step-local progress (0..1) into the overall range.
struct ScaledProgress<'a> {
    inner: &'a dyn ProgressSink,
    base: f32,
    span: f32,
}

impl ProgressSink for ScaledProgress<'_> {
    fn report(&self, fraction: f32, message: Option<&str>) {
        self.inner.report(self.base + self.span * fraction.clamp(0.0, 1.0), message);
    }
}

/// Scratch directory removed on drop.
struct TempDir<'a> {
    platform: &'a dyn PlatformAdapter,
    path: PathBuf,
}

impl<'a> TempDir<'a> {
    fn create(platform: &'a dyn PlatformAdapter, prefix: &str) -> Result<Self> {
        let path = platform.create_temp_dir(prefix)?;
        Ok(Self { platform, path })
    }
    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir<'_> {
    fn drop(&mut self) {
        if let Err(e) = self.platform.remove_dir_all(&self.path) {
            warn!(path = %self.path.display(), error = %e, "failed to remove temp dir");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::builtin::register_builtin;
    use crate::platform::{NativePlatform, PlatformPaths};
    use crate::runtime::NoProgress;
    use std::sync::Mutex;

    fn core(root: &Path) -> ConverterCore {
        let platform = Arc::new(NativePlatform::new(PlatformPaths::under(root)).unwrap());
        let mut engines = EngineRegistry::new();
        register_builtin(&mut engines).unwrap();
        ConverterCore::new(platform, engines)
    }

    #[test]
    fn converts_txt_to_html_end_to_end() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core(tmp.path());
        let input = tmp.path().join("in.txt");
        fs::write(&input, "Hello <b>\n\nSecond").unwrap();
        let output = tmp.path().join("out.html");

        let seen = Mutex::new(Vec::<f32>::new());
        let progress = |f: f32, _m: Option<&str>| seen.lock().unwrap().push(f);

        let req = ConversionRequest::new("job-1", &input, &output, "html");
        let res = core.convert(&req, &progress, &CancellationToken::new());

        assert!(res.is_success(), "{:?}", res.error);
        assert_eq!(res.source_format.unwrap().as_str(), "txt");
        assert_eq!(res.steps.len(), 1);
        let html = fs::read_to_string(&output).unwrap();
        assert!(html.contains("<p>Hello &lt;b&gt;</p>"));
        assert!(html.contains("<p>Second</p>"));
        assert!(seen.lock().unwrap().last().copied().unwrap() >= 1.0);
        // temp dir cleaned up
        assert_eq!(fs::read_dir(&core.platform().paths().temp_dir).unwrap().count(), 0);
    }

    #[test]
    fn refuses_to_overwrite_unless_asked() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core(tmp.path());
        let input = tmp.path().join("in.txt");
        let output = tmp.path().join("out.md");
        fs::write(&input, "x").unwrap();
        fs::write(&output, "old").unwrap();

        let mut req = ConversionRequest::new("job-2", &input, &output, "md");
        let res = core.convert(&req, &NoProgress, &CancellationToken::new());
        assert_eq!(res.status, ConversionStatus::Failed);
        assert_eq!(res.error.as_ref().unwrap().code, "output_exists");

        req.overwrite = true;
        let res = core.convert(&req, &NoProgress, &CancellationToken::new());
        assert!(res.is_success());
        assert_eq!(fs::read_to_string(&output).unwrap(), "x");
    }

    #[test]
    fn reports_missing_route_and_cancellation() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core(tmp.path());
        let input = tmp.path().join("in.txt");
        fs::write(&input, "x").unwrap();

        let req = ConversionRequest::new("job-3", &input, tmp.path().join("o.png"), "png");
        let res = core.convert(&req, &NoProgress, &CancellationToken::new());
        assert_eq!(res.error.unwrap().code, "no_route");

        let token = CancellationToken::new();
        token.cancel();
        let req = ConversionRequest::new("job-4", &input, tmp.path().join("o.md"), "md");
        let res = core.convert(&req, &NoProgress, &token);
        assert_eq!(res.status, ConversionStatus::Cancelled);
    }

    fn write_png(path: &Path, w: u32, h: u32) {
        let mut img = image::RgbaImage::new(w, h);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = image::Rgba([(x % 255) as u8, (y % 255) as u8, 90, 255]);
        }
        img.save(path).unwrap();
    }

    #[test]
    fn builds_thumbnails_with_the_builtin_image_engine() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core(tmp.path());
        let input = tmp.path().join("pic.png");
        write_png(&input, 200, 100);

        let res = core
            .thumbnail(&input, &tmp.path().join("thumb"), 50, None, &CancellationToken::new())
            .unwrap();
        assert_eq!(res.output.extension().unwrap(), "png");
        assert_eq!(res.engine_id, "builtin.image");
        let img = image::open(&res.output).unwrap();
        assert_eq!((img.width(), img.height()), (50, 25));
        assert!(core.thumbnail_formats().iter().any(|f| f.as_str() == "png"));

        // formats nobody can preview are reported, not guessed
        let text = tmp.path().join("a.txt");
        fs::write(&text, "x").unwrap();
        let err = core
            .thumbnail(&text, &tmp.path().join("t2"), 50, None, &CancellationToken::new())
            .unwrap_err();
        assert_eq!(err.code(), "unsupported_operation");
        assert!(core.thumbnail(&input, &tmp.path().join("t3"), 5, None, &CancellationToken::new()).is_err());
    }

    #[test]
    fn presets_and_compress_operation_run_end_to_end() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core(tmp.path());
        let input = tmp.path().join("big.png");
        write_png(&input, 3000, 1000);

        // preset "small" caps the longest side at 1600 px
        let jpg = tmp.path().join("small.jpg");
        let mut req = ConversionRequest::new("p1", &input, &jpg, "jpeg");
        req.options.insert("quality_preset".into(), "small".into());
        let res = core.convert(&req, &NoProgress, &CancellationToken::new());
        assert!(res.is_success(), "{:?}", res.error);
        assert_eq!(image::open(&jpg).unwrap().width(), 1600);

        // same-format operation: re-encode the jpeg
        let again = tmp.path().join("again.jpg");
        let mut op = ConversionRequest::new("p2", &jpg, &again, "jpeg");
        op.options.insert("operation".into(), "compress".into());
        op.options.insert("quality".into(), "50".into());
        let res = core.convert(&op, &NoProgress, &CancellationToken::new());
        assert!(res.is_success(), "{:?}", res.error);
        assert!(fs::metadata(&again).unwrap().len() < fs::metadata(&jpg).unwrap().len());

        // unknown preset and unsupported operation are request errors
        let mut bad = ConversionRequest::new("p3", &input, tmp.path().join("x.jpg"), "jpeg");
        bad.options.insert("quality_preset".into(), "ultra".into());
        assert_eq!(core.convert(&bad, &NoProgress, &CancellationToken::new()).error.unwrap().code, "invalid_request");

        let mut rot = ConversionRequest::new("p4", &jpg, tmp.path().join("r.jpg"), "jpeg");
        rot.options.insert("operation".into(), "rotate".into());
        assert_eq!(core.convert(&rot, &NoProgress, &CancellationToken::new()).error.unwrap().code, "unsupported_operation");
    }
}
