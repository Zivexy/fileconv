//! libvips engine (through the `vips` command-line tool).
//!
//! Supported formats are discovered at runtime from `vips -l`, because the
//! available loaders/savers depend on how libvips was built (libheif, librsvg, ...).
//!
//! Options: `quality` (1-100, default 90; jpeg/webp/avif/heic), `compression`
//! (0-9, png, default 6), `max_size` (shrink so the longest side is at most N px),
//! `metadata` (`keep` = default, or `strip`; the legacy `keep_metadata=true` still works).
//!
//! When metadata is stripped the EXIF orientation is applied to the pixels first
//! (`vips autorot`), otherwise portrait photos would turn sideways.
//! Same-format operation `compress` (jpeg, png, webp, tiff, avif, heic): re-encode
//! with `quality` (default 80) and optional `max_size`.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::engine::tools::{absolute, ensure_output, int_option, run_tool, ToolLocator};
use crate::engine::{
    Capability, ConversionEngine, EngineAvailability, EngineContext, EngineDescriptor, EngineJob, EngineKind,
    EngineOutput, OperationCapability, ThumbnailCapability, ThumbnailJob,
};
use crate::format::FormatId;
use crate::error::{ConvError, Result};
use crate::platform::{PlatformAdapter, ProcessSpec};
use crate::runtime::CancellationToken;

const ID: &str = "libvips";

/// (format id, loader nicknames, saver nicknames)
const FORMATS: &[(&str, &[&str], &[&str])] = &[
    ("png", &["pngload"], &["pngsave"]),
    ("jpeg", &["jpegload"], &["jpegsave"]),
    ("webp", &["webpload"], &["webpsave"]),
    ("tiff", &["tiffload"], &["tiffsave"]),
    ("gif", &["gifload", "magickload"], &["gifsave", "magicksave"]),
    ("heic", &["heifload"], &["heifsave"]),
    ("avif", &["heifload"], &["heifsave"]),
    ("svg", &["svgload"], &[]),
    ("bmp", &["magickload"], &[]),
];

#[derive(Debug, Clone, Default)]
pub(crate) struct Probe {
    pub load: HashSet<String>,
    pub save: HashSet<String>,
}

/// Extracts supported formats from the text printed by `vips -l`.
pub(crate) fn parse_probe(listing: &str) -> Probe {
    let has = |nick: &str| listing.contains(&format!("({nick})"));
    let mut p = Probe::default();
    for (fmt, loaders, savers) in FORMATS {
        if loaders.iter().any(|n| has(n)) {
            p.load.insert((*fmt).to_string());
        }
        if savers.iter().any(|n| has(n)) {
            p.save.insert((*fmt).to_string());
        }
    }
    p
}

pub struct VipsEngine {
    tools: Arc<ToolLocator>,
    probe: Mutex<Option<Probe>>,
}

impl VipsEngine {
    pub fn new(tools: Arc<ToolLocator>) -> Self {
        Self {
            tools,
            probe: Mutex::new(None),
        }
    }

    fn fail(message: impl Into<String>) -> ConvError {
        ConvError::EngineFailed {
            engine: ID.into(),
            message: message.into(),
        }
    }

    fn probe(&self) -> Option<Probe> {
        self.tools.find("vips")?;
        let mut guard = self.probe.lock().ok()?;
        if let Some(p) = guard.as_ref() {
            return Some(p.clone());
        }
        let vips = self.tools.find("vips")?;
        let spec = ProcessSpec::new(vips.to_string_lossy())
            .arg("-l")
            .timeout(Duration::from_secs(20));
        let probe = match self.tools.platform().run_process(&spec, &CancellationToken::new()) {
            Ok(out) if out.success => {
                let p = parse_probe(&out.stdout);
                if p.save.is_empty() && p.load.is_empty() {
                    default_probe()
                } else {
                    p
                }
            }
            _ => default_probe(),
        };
        *guard = Some(probe.clone());
        Some(probe)
    }
}

fn default_probe() -> Probe {
    let set = |items: &[&str]| items.iter().map(|s| s.to_string()).collect();
    Probe {
        load: set(&["png", "jpeg", "webp", "tiff", "gif"]),
        save: set(&["png", "jpeg", "webp", "tiff"]),
    }
}

fn lossy_target(f: &str) -> bool {
    matches!(f, "jpeg" | "webp" | "avif" | "heic" | "gif")
}

/// `true` unless the request asks for `metadata=strip` (or the legacy `keep_metadata=false`).
pub(crate) fn keep_metadata(options: &BTreeMap<String, String>) -> bool {
    match options.get("metadata").map(String::as_str) {
        Some("strip") => false,
        Some(_) => true,
        None => options.get("keep_metadata").map(|v| v != "false").unwrap_or(true),
    }
}

/// Saver options in vips' `file.ext[opt=..,opt]` syntax.
pub(crate) fn saver_options(to: &str, options: &BTreeMap<String, String>) -> Result<String> {
    let mut opts: Vec<String> = Vec::new();
    match to {
        "jpeg" => {
            let q = int_option(ID, options, "quality", 90, 1, 100)?;
            opts.push(format!("Q={q}"));
            opts.push("optimize_coding".into());
        }
        "webp" | "avif" | "heic" => {
            let q = int_option(ID, options, "quality", 85, 1, 100)?;
            opts.push(format!("Q={q}"));
            if to == "avif" {
                opts.push("compression=av1".into()); // heifsave defaults to HEVC
            }
        }
        "png" => {
            let c = int_option(ID, options, "compression", 6, 0, 9)?;
            opts.push(format!("compression={c}"));
        }
        "tiff" => opts.push("compression=deflate".into()),
        _ => {}
    }
    if !keep_metadata(options) && to != "gif" {
        opts.push("strip".into());
    }
    Ok(if opts.is_empty() {
        String::new()
    } else {
        format!("[{}]", opts.join(","))
    })
}

pub(crate) fn build_args(
    input: &Path,
    output: &Path,
    to: &str,
    options: &BTreeMap<String, String>,
) -> Result<Vec<String>> {
    let out = format!("{}{}", output.to_string_lossy(), saver_options(to, options)?);
    let input = input.to_string_lossy().into_owned();
    let keep = keep_metadata(options);
    if options.contains_key("max_size") {
        let size = int_option(ID, options, "max_size", 0, 1, 65535)?;
        let mut a = vec![
            "thumbnail".to_string(),
            input,
            out,
            size.to_string(),
            "--size".into(),
            "down".into(),
        ];
        if keep {
            a.push("--no-rotate".into()); // keep the orientation tag consistent with the pixels
        }
        Ok(a)
    } else if keep {
        Ok(vec!["copy".into(), input, out])
    } else {
        Ok(vec!["autorot".into(), input, out])
    }
}

impl ConversionEngine for VipsEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: ID.into(),
            name: "libvips".into(),
            version: None,
            kind: EngineKind::External,
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        let Some(probe) = self.probe() else {
            return Vec::new();
        };
        let mut caps = Vec::new();
        for src in &probe.load {
            for dst in &probe.save {
                if src != dst {
                    let cost = if src == "svg" { 12 } else { 8 };
                    let mut c = Capability::new(src.as_str(), dst.as_str(), cost);
                    if lossy_target(dst) {
                        c = c.lossy();
                    }
                    caps.push(c);
                }
            }
        }
        caps
    }

    fn operations(&self) -> Vec<OperationCapability> {
        let Some(probe) = self.probe() else {
            return Vec::new();
        };
        let mut ops: Vec<OperationCapability> = probe
            .load
            .intersection(&probe.save)
            .map(|f| OperationCapability {
                format: FormatId::new(f),
                name: "compress".into(),
                description: "Re-encode to reduce size. Options: quality (default 80), max_size, metadata".into(),
                cost: 8,
            })
            .collect();
        ops.sort_by(|a, b| a.format.cmp(&b.format));
        ops
    }

    fn thumbnail_formats(&self) -> Vec<ThumbnailCapability> {
        let Some(probe) = self.probe() else {
            return Vec::new();
        };
        let mut v: Vec<ThumbnailCapability> = probe
            .load
            .iter()
            .map(|f| ThumbnailCapability::new(f.as_str(), if f == "svg" { 12 } else { 8 }))
            .collect();
        v.sort_by(|a, b| a.format.cmp(&b.format));
        v
    }

    fn thumbnail(&self, job: &ThumbnailJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        let vips = self
            .tools
            .find("vips")
            .ok_or_else(|| Self::fail(self.tools.missing_reason("vips")))?;
        let to = if job.output.extension().and_then(|e| e.to_str()) == Some("jpg") { "jpeg" } else { "png" };
        let mut options = BTreeMap::new();
        options.insert("max_size".to_string(), job.max_size.to_string());
        options.insert("metadata".to_string(), "strip".to_string());
        options.insert("quality".to_string(), "80".to_string());
        options.insert("compression".to_string(), "6".to_string());

        let mut input = absolute(&job.input)?;
        let name = input.to_string_lossy();
        if name.contains('[') || name.contains(']') {
            let copy = ctx.temp_dir.join(format!("vips-thumb-in.{}", job.from));
            fs::copy(&input, &copy)?;
            input = copy;
        }
        let args = build_args(&input, &job.output, to, &options)?;
        let spec = ProcessSpec::new(vips.to_string_lossy()).args(args).timeout(Duration::from_secs(120));
        run_tool(ctx, ID, spec, None)?;
        let bytes = ensure_output(ID, &job.output)?;
        Ok(EngineOutput { output: job.output.clone(), bytes_written: bytes, warnings: Vec::new() })
    }

    fn availability(&self, _platform: &dyn PlatformAdapter) -> EngineAvailability {
        if self.tools.find("vips").is_some() {
            EngineAvailability::Available
        } else {
            EngineAvailability::Unavailable(self.tools.missing_reason("vips (libvips-tools)"))
        }
    }

    fn refresh(&self) {
        self.tools.clear();
        if let Ok(mut g) = self.probe.lock() {
            *g = None;
        }
    }

    fn convert(&self, job: &EngineJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        let vips = self
            .tools
            .find("vips")
            .ok_or_else(|| Self::fail(self.tools.missing_reason("vips")))?;
        let probe = self.probe().unwrap_or_default();
        let (from, to) = (job.from.as_str(), job.to.as_str());
        if !probe.load.contains(from) || !probe.save.contains(to) {
            return Err(Self::fail(format!("this libvips build cannot convert {from} -> {to}")));
        }
        let mut options = job.options.clone();
        match job.operation.as_deref() {
            None => {}
            Some("compress") => {
                options.entry("quality".to_string()).or_insert_with(|| "80".to_string());
                if to == "png" {
                    options.entry("compression".to_string()).or_insert_with(|| "9".to_string());
                }
            }
            Some(other) => return Err(Self::fail(format!("unknown operation '{other}'"))),
        }

        // `[` in an input name would be parsed by vips as loader options.
        let mut input = absolute(&job.input)?;
        let name = input.to_string_lossy();
        if name.contains('[') || name.contains(']') {
            let copy = ctx.temp_dir.join(format!("vips-in.{from}"));
            fs::copy(&input, &copy)?;
            input = copy;
        }

        ctx.progress.report(0.05, Some("libvips"));
        let args = build_args(&input, &job.output, to, &options)?;
        let spec = ProcessSpec::new(vips.to_string_lossy())
            .args(args)
            .timeout(Duration::from_secs(15 * 60));
        run_tool(ctx, ID, spec, None)?;
        let bytes = ensure_output(ID, &job.output)?;
        ctx.progress.report(1.0, None);
        Ok(EngineOutput {
            output: job.output.clone(),
            bytes_written: bytes,
            warnings: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn opts(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn parses_vips_listing() {
        let listing = "VipsForeignLoadPng (pngload), load png\n VipsForeignSaveJpegFile (jpegsave), save jpeg\n VipsForeignSavePngFile (pngsave), save png\n";
        let p = parse_probe(listing);
        assert!(p.load.contains("png") && !p.load.contains("jpeg"));
        assert!(p.save.contains("jpeg") && p.save.contains("png"));
    }

    #[test]
    fn saver_option_strings() {
        assert_eq!(saver_options("jpeg", &opts(&[("quality", "70"), ("metadata", "strip")])).unwrap(), "[Q=70,optimize_coding,strip]");
        assert_eq!(saver_options("png", &opts(&[])).unwrap(), "[compression=6]"); // metadata is kept by default
        assert_eq!(saver_options("webp", &opts(&[("metadata", "strip")])).unwrap(), "[Q=85,strip]");
        assert!(saver_options("jpeg", &opts(&[("quality", "0")])).is_err());
    }

    #[test]
    fn copy_vs_thumbnail_args() {
        let i = PathBuf::from("/in.png");
        let o = PathBuf::from("/out.jpg");
        let a = build_args(&i, &o, "jpeg", &opts(&[])).unwrap();
        assert_eq!(a[0], "copy");
        assert_eq!(a[2], "/out.jpg[Q=90,optimize_coding]");
        let a = build_args(&i, &o, "jpeg", &opts(&[("max_size", "800"), ("metadata", "strip")])).unwrap();
        assert_eq!(&a[0], "thumbnail");
        assert_eq!(&a[3..], ["800", "--size", "down"]);
        let a = build_args(&i, &o, "jpeg", &opts(&[("max_size", "800")])).unwrap();
        assert_eq!(a.last().unwrap(), "--no-rotate");
        let a = build_args(&i, &o, "png", &opts(&[("metadata", "strip")])).unwrap();
        assert_eq!(a[0], "autorot"); // strip must not lose the orientation
        assert!(keep_metadata(&opts(&[("keep_metadata", "true")])));
        assert!(!keep_metadata(&opts(&[("keep_metadata", "false")])));
    }
}
