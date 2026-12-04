//! Pure-Rust image engine (the `image` crate). It is the fallback where libvips
//! cannot run (Android) or is not installed.
//!
//! Formats: png, jpeg, gif, webp (lossless encoder), bmp, tiff.
//! Options: `quality` (1-100, jpeg), `max_size` (longest side in px).
//! Metadata is not preserved (EXIF orientation is applied to the pixels first).
//! Same-format operation `compress`: jpeg (re-encode at `quality`, default 85) and
//! png (best deflate).

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};

use crate::engine::tools::int_option;
use crate::engine::{
    Capability, ConversionEngine, EngineContext, EngineDescriptor, EngineJob, EngineKind, EngineOutput,
    OperationCapability, ThumbnailCapability, ThumbnailJob,
};
use crate::error::{ConvError, Result};
use crate::format::FormatId;

const ID: &str = "builtin.image";
const FORMATS: [&str; 6] = ["png", "jpeg", "gif", "webp", "bmp", "tiff"];

pub struct ImageEngine;

fn fail(message: impl Into<String>) -> ConvError {
    ConvError::EngineFailed {
        engine: ID.into(),
        message: message.into(),
    }
}

fn img_err(e: image::ImageError) -> ConvError {
    fail(e.to_string())
}

/// Loads an image and applies its EXIF orientation.
fn load(path: &Path) -> Result<DynamicImage> {
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut decoder = reader.into_decoder().map_err(img_err)?;
    let orientation = decoder.orientation().map_err(img_err)?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(img_err)?;
    img.apply_orientation(orientation);
    Ok(img)
}

/// Shrinks so the longest side is at most `max` (never enlarges).
fn fit(img: DynamicImage, max: u32) -> DynamicImage {
    if img.width().max(img.height()) <= max {
        img
    } else {
        img.resize(max, max, FilterType::Lanczos3)
    }
}

/// Reduces exotic pixel layouts to plain RGB(A) 8-bit that every encoder accepts.
fn normalize(img: DynamicImage) -> DynamicImage {
    if img.color().has_alpha() {
        DynamicImage::ImageRgba8(img.to_rgba8())
    } else {
        DynamicImage::ImageRgb8(img.to_rgb8())
    }
}

fn save(img: DynamicImage, path: &Path, format: &str, quality: u8) -> Result<()> {
    match format {
        "jpeg" => {
            let rgb = DynamicImage::ImageRgb8(img.to_rgb8());
            let writer = BufWriter::new(File::create(path)?);
            rgb.write_with_encoder(JpegEncoder::new_with_quality(writer, quality)).map_err(img_err)
        }
        "png" => {
            let img = normalize(img);
            let writer = BufWriter::new(File::create(path)?);
            img.write_with_encoder(PngEncoder::new_with_quality(writer, CompressionType::Best, PngFilter::Adaptive))
                .map_err(img_err)
        }
        other => {
            let fmt = match other {
                "gif" => ImageFormat::Gif,
                "webp" => ImageFormat::WebP,
                "bmp" => ImageFormat::Bmp,
                "tiff" => ImageFormat::Tiff,
                _ => return Err(fail(format!("unsupported target format {other}"))),
            };
            normalize(img).save_with_format(path, fmt).map_err(img_err)
        }
    }
}

impl ConversionEngine for ImageEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: ID.into(),
            name: "Built-in image converter (pure Rust)".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
            kind: EngineKind::Builtin,
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        let mut caps = Vec::new();
        for from in FORMATS {
            for to in FORMATS {
                if from != to {
                    let mut c = Capability::new(from, to, 14);
                    if matches!(to, "jpeg" | "gif") {
                        c = c.lossy();
                    }
                    caps.push(c);
                }
            }
        }
        caps
    }

    fn operations(&self) -> Vec<OperationCapability> {
        ["jpeg", "png"]
            .iter()
            .map(|f| OperationCapability {
                format: FormatId::new(f),
                name: "compress".into(),
                description: "Re-encode to reduce size. Options: quality (jpeg, default 85), max_size".into(),
                cost: 14,
            })
            .collect()
    }

    fn thumbnail_formats(&self) -> Vec<ThumbnailCapability> {
        FORMATS.iter().map(|f| ThumbnailCapability::new(*f, 15)).collect()
    }

    fn convert(&self, job: &EngineJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        let to = job.to.as_str();
        if !FORMATS.contains(&to) || !FORMATS.contains(&job.from.as_str()) {
            return Err(fail(format!("unsupported conversion {} -> {to}", job.from)));
        }
        let compress = job.operation.as_deref() == Some("compress");
        if let Some(op) = job.operation.as_deref() {
            if op != "compress" || !matches!(to, "jpeg" | "png") {
                return Err(fail(format!("unsupported operation '{op}' for {to}")));
            }
        }
        let default_quality = if compress { 85 } else { 90 };
        let quality = int_option(ID, &job.options, "quality", default_quality, 1, 100)? as u8;

        ctx.progress.report(0.1, Some("decoding"));
        let mut img = load(&job.input)?;
        ctx.cancel.check()?;
        if job.options.contains_key("max_size") {
            let max = int_option(ID, &job.options, "max_size", 0, 1, 65535)? as u32;
            img = fit(img, max);
        }
        ctx.progress.report(0.6, Some("encoding"));
        save(img, &job.output, to, quality)?;

        let bytes = std::fs::metadata(&job.output)?.len();
        ctx.progress.report(1.0, None);
        let mut warnings = Vec::new();
        if job.options.get("metadata").map(String::as_str) == Some("keep") {
            warnings.push("metadata is not preserved by the built-in image engine".into());
        }
        Ok(EngineOutput {
            output: job.output.clone(),
            bytes_written: bytes,
            warnings,
        })
    }

    fn thumbnail(&self, job: &ThumbnailJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        let img = fit(load(&job.input)?, job.max_size);
        let is_jpg = job.output.extension().and_then(|e| e.to_str()) == Some("jpg");
        let fmt = if is_jpg { "jpeg" } else { "png" };
        save(img, &job.output, fmt, 80)?;
        Ok(EngineOutput {
            output: job.output.clone(),
            bytes_written: std::fs::metadata(&job.output)?.len(),
            warnings: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{NativePlatform, PlatformPaths};
    use crate::runtime::{CancellationToken, NoProgress};
    use std::collections::BTreeMap;

    fn run(from: &str, to: &str, input: &Path, output: &Path, options: &[(&str, &str)], op: Option<&str>) -> Result<EngineOutput> {
        let tmp = tempfile::tempdir().unwrap();
        let platform = NativePlatform::new(PlatformPaths::under(tmp.path())).unwrap();
        let cancel = CancellationToken::new();
        let ctx = EngineContext {
            platform: &platform,
            progress: &NoProgress,
            cancel: &cancel,
            temp_dir: tmp.path().to_path_buf(),
        };
        let job = EngineJob {
            input: input.to_path_buf(),
            output: output.to_path_buf(),
            from: from.into(),
            to: to.into(),
            operation: op.map(str::to_string),
            options: options.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>(),
        };
        ImageEngine.convert(&job, &ctx)
    }

    fn sample_png(dir: &Path) -> std::path::PathBuf {
        let path = dir.join("in.png");
        let mut img = image::RgbaImage::new(40, 20);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = image::Rgba([(x * 6) as u8, (y * 12) as u8, 128, 255]);
        }
        img.save(&path).unwrap();
        path
    }

    #[test]
    fn converts_between_formats_and_resizes() {
        let tmp = tempfile::tempdir().unwrap();
        let input = sample_png(tmp.path());

        let jpg = tmp.path().join("out.jpg");
        run("png", "jpeg", &input, &jpg, &[("quality", "80")], None).unwrap();
        assert_eq!(image::open(&jpg).unwrap().width(), 40);

        let small = tmp.path().join("small.png");
        run("png", "png", &input, &small, &[("max_size", "10")], Some("compress")).unwrap();
        let out = image::open(&small).unwrap();
        assert_eq!((out.width(), out.height()), (10, 5));

        for (fmt, name) in [("webp", "o.webp"), ("bmp", "o.bmp"), ("gif", "o.gif"), ("tiff", "o.tiff")] {
            let p = tmp.path().join(name);
            run("png", fmt, &input, &p, &[], None).unwrap();
            assert!(p.metadata().unwrap().len() > 0, "{fmt}");
        }
    }

    #[test]
    fn rejects_unknown_operations() {
        let tmp = tempfile::tempdir().unwrap();
        let input = sample_png(tmp.path());
        let out = tmp.path().join("o.png");
        assert!(run("png", "png", &input, &out, &[], Some("rotate")).is_err());
    }
}
