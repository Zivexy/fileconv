//! PDF engine (qpdf, Poppler, Ghostscript).
//!
//! Conversions
//! * `pdf -> png | jpeg`  (pdftoppm) – options: `page` (default 1), `dpi` (default 150, 36-600), `quality` (jpeg)
//! * `pdf -> txt`         (pdftotext) – options: `page` (optional), `layout` (`false` disables)
//!
//! Operations (`operation=<name>`, source and target are both `pdf`)
//! * `extract_pages` (qpdf) – `pages`, e.g. `1-3,5,8-z`
//! * `rotate`        (qpdf) – `angle` (90/180/270/-90), optional `pages`
//! * `merge`         (qpdf) – `extra_inputs`: other PDFs, one path per line (appended after the input)
//! * `optimize`      (qpdf) – lossless structural compression
//! * `compress`      (Ghostscript) – lossy size reduction, `quality`: screen | ebook (default) | printer | prepress

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::engine::tools::{absolute, ensure_output, int_option, run_tool, run_tool_codes, ToolLocator};
use crate::engine::{
    Capability, ConversionEngine, EngineAvailability, EngineContext, EngineDescriptor, EngineJob, EngineKind,
    EngineOutput, OperationCapability, ThumbnailCapability, ThumbnailJob,
};
use crate::error::{ConvError, Result};
use crate::format::FormatId;
use crate::platform::{PlatformAdapter, ProcessSpec};

const ID: &str = "pdf-tools";
/// qpdf: 0 = ok, 3 = finished with warnings.
const QPDF_OK: [i32; 2] = [0, 3];
const GS_NAMES: [&str; 3] = ["gs", "gswin64c", "gswin32c"];

pub struct PdfEngine {
    tools: Arc<ToolLocator>,
}

impl PdfEngine {
    pub fn new(tools: Arc<ToolLocator>) -> Self {
        Self { tools }
    }

    fn fail(message: impl Into<String>) -> ConvError {
        ConvError::EngineFailed {
            engine: ID.into(),
            message: message.into(),
        }
    }

    fn require(&self, names: &[&str]) -> Result<PathBuf> {
        self.tools
            .find_any(names)
            .ok_or_else(|| Self::fail(self.tools.missing_reason(&names.join(" / "))))
    }
}

/// Page ranges as understood by qpdf (`1-3,5,z`, `r2-r1`): digits, `,`, `-`, `z`, `r`, `:`.
pub(crate) fn validate_pages(pages: &str) -> Result<&str> {
    let ok = !pages.is_empty()
        && pages
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ',' | '-' | 'z' | 'r' | ':'))
        && !pages.starts_with('-');
    if ok {
        Ok(pages)
    } else {
        Err(PdfEngine::fail(format!("invalid page range '{pages}'")))
    }
}

/// Parses the angle for `rotate` into a signed qpdf value (`+90`, `+180`, `+270`, `-90`).
pub(crate) fn rotation_arg(angle: &str) -> Result<String> {
    match angle.trim().trim_start_matches('+') {
        "90" => Ok("+90".into()),
        "180" => Ok("+180".into()),
        "270" => Ok("+270".into()),
        "-90" => Ok("-90".into()),
        other => Err(PdfEngine::fail(format!("angle must be 90, 180, 270 or -90, got '{other}'"))),
    }
}

fn extra_inputs(job: &EngineJob) -> Result<Vec<PathBuf>> {
    let raw = job.options.get("extra_inputs").map(String::as_str).unwrap_or("");
    let mut out = Vec::new();
    for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let p = absolute(Path::new(line))?;
        if !p.is_file() {
            return Err(PdfEngine::fail(format!("merge input not found: {line}")));
        }
        out.push(p);
    }
    if out.is_empty() {
        return Err(PdfEngine::fail("merge needs the 'extra_inputs' option (one path per line)"));
    }
    Ok(out)
}

impl ConversionEngine for PdfEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: ID.into(),
            name: "PDF tools (qpdf, Poppler, Ghostscript)".into(),
            version: None,
            kind: EngineKind::External,
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        let mut caps = Vec::new();
        if self.tools.find("pdftoppm").is_some() {
            caps.push(Capability::new("pdf", "png", 20));
            caps.push(Capability::new("pdf", "jpeg", 20).lossy());
        }
        if self.tools.find("pdftotext").is_some() {
            caps.push(Capability::new("pdf", "txt", 20).lossy());
        }
        caps
    }

    fn thumbnail_formats(&self) -> Vec<ThumbnailCapability> {
        if self.tools.find("pdftoppm").is_some() {
            vec![ThumbnailCapability::new("pdf", 25)]
        } else {
            Vec::new()
        }
    }

    fn thumbnail(&self, job: &ThumbnailJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        let pdftoppm = self.require(&["pdftoppm"])?;
        let input = absolute(&job.input)?;
        let jpeg = job.output.extension().and_then(|e| e.to_str()) == Some("jpg");
        let args = vec![
            String::from(if jpeg { "-jpeg" } else { "-png" }),
            "-f".into(),
            "1".into(),
            "-l".into(),
            "1".into(),
            "-singlefile".into(),
            "-scale-to".into(),
            job.max_size.to_string(),
            input.to_string_lossy().into_owned(),
            job.output.with_extension("").to_string_lossy().into_owned(),
        ];
        let spec = ProcessSpec::new(pdftoppm.to_string_lossy()).args(args).timeout(std::time::Duration::from_secs(60));
        run_tool(ctx, ID, spec, None)?;
        let bytes = ensure_output(ID, &job.output)?;
        Ok(EngineOutput { output: job.output.clone(), bytes_written: bytes, warnings: Vec::new() })
    }

    fn operations(&self) -> Vec<OperationCapability> {
        let pdf = FormatId::new("pdf");
        let op = |name: &str, description: &str, cost: u32| OperationCapability {
            format: pdf.clone(),
            name: name.into(),
            description: description.into(),
            cost,
        };
        let mut ops = Vec::new();
        if self.tools.find("qpdf").is_some() {
            ops.push(op("extract_pages", "Keep selected pages. Options: pages (e.g. 1-3,5)", 5));
            ops.push(op("rotate", "Rotate pages. Options: angle (90/180/270/-90), pages", 5));
            ops.push(op("merge", "Append other PDFs. Options: extra_inputs (one path per line)", 5));
            ops.push(op("optimize", "Lossless structural compression", 8));
        }
        if self.tools.find_any(&GS_NAMES).is_some() {
            ops.push(op("compress", "Reduce size (lossy). Options: quality (screen/ebook/printer/prepress)", 25));
        }
        ops
    }

    fn availability(&self, _platform: &dyn PlatformAdapter) -> EngineAvailability {
        let any = self.tools.find("qpdf").is_some()
            || self.tools.find("pdftoppm").is_some()
            || self.tools.find("pdftotext").is_some()
            || self.tools.find_any(&GS_NAMES).is_some();
        if any {
            EngineAvailability::Available
        } else {
            EngineAvailability::Unavailable(self.tools.missing_reason("qpdf, poppler-utils (pdftoppm, pdftotext) or ghostscript"))
        }
    }

    fn refresh(&self) {
        self.tools.clear();
    }

    fn convert(&self, job: &EngineJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        ctx.progress.report(0.05, Some("pdf"));
        let input = absolute(&job.input)?;
        let output = job.output.clone();
        let o = &job.options;

        match job.operation.as_deref() {
            Some("extract_pages") => {
                let qpdf = self.require(&["qpdf"])?;
                let pages = validate_pages(o.get("pages").map(String::as_str).unwrap_or(""))?;
                let spec = ProcessSpec::new(qpdf.to_string_lossy()).args([
                    input.to_string_lossy().into_owned(),
                    "--pages".into(),
                    ".".into(),
                    pages.to_string(),
                    "--".into(),
                    output.to_string_lossy().into_owned(),
                ]);
                run_tool_codes(ctx, ID, spec, None, &QPDF_OK)?;
            }
            Some("rotate") => {
                let qpdf = self.require(&["qpdf"])?;
                let angle = rotation_arg(o.get("angle").map(String::as_str).unwrap_or(""))?;
                let pages = validate_pages(o.get("pages").map(String::as_str).unwrap_or("1-z"))?;
                let spec = ProcessSpec::new(qpdf.to_string_lossy()).args([
                    format!("--rotate={angle}:{pages}"),
                    input.to_string_lossy().into_owned(),
                    output.to_string_lossy().into_owned(),
                ]);
                run_tool_codes(ctx, ID, spec, None, &QPDF_OK)?;
            }
            Some("merge") => {
                let qpdf = self.require(&["qpdf"])?;
                let mut args = vec!["--empty".to_string(), "--pages".into(), input.to_string_lossy().into_owned()];
                for extra in extra_inputs(job)? {
                    args.push(extra.to_string_lossy().into_owned());
                }
                args.push("--".into());
                args.push(output.to_string_lossy().into_owned());
                run_tool_codes(ctx, ID, ProcessSpec::new(qpdf.to_string_lossy()).args(args), None, &QPDF_OK)?;
            }
            Some("optimize") => {
                let qpdf = self.require(&["qpdf"])?;
                let spec = ProcessSpec::new(qpdf.to_string_lossy()).args([
                    "--object-streams=generate".to_string(),
                    "--compress-streams=y".into(),
                    "--recompress-flate".into(),
                    "--compression-level=9".into(),
                    input.to_string_lossy().into_owned(),
                    output.to_string_lossy().into_owned(),
                ]);
                run_tool_codes(ctx, ID, spec, None, &QPDF_OK)?;
            }
            Some("compress") => {
                let gs = self.require(&GS_NAMES)?;
                let q = o.get("quality").map(String::as_str).unwrap_or("ebook");
                if !matches!(q, "screen" | "ebook" | "printer" | "prepress") {
                    return Err(Self::fail(format!("unknown quality '{q}'")));
                }
                let spec = ProcessSpec::new(gs.to_string_lossy()).args([
                    "-sDEVICE=pdfwrite".to_string(),
                    "-dCompatibilityLevel=1.5".into(),
                    format!("-dPDFSETTINGS=/{q}"),
                    "-dNOPAUSE".into(),
                    "-dQUIET".into(),
                    "-dBATCH".into(),
                    "-dSAFER".into(),
                    format!("-sOutputFile={}", output.to_string_lossy()),
                    input.to_string_lossy().into_owned(),
                ]);
                run_tool(ctx, ID, spec, None)?;
            }
            Some(other) => return Err(Self::fail(format!("unknown operation '{other}'"))),
            None => self.convert_format(job, ctx, &input)?,
        }

        let bytes = ensure_output(ID, &output)?;
        ctx.progress.report(1.0, None);
        Ok(EngineOutput {
            output,
            bytes_written: bytes,
            warnings: Vec::new(),
        })
    }
}

impl PdfEngine {
    fn convert_format(&self, job: &EngineJob, ctx: &EngineContext<'_>, input: &Path) -> Result<()> {
        let o = &job.options;
        match job.to.as_str() {
            "png" | "jpeg" => {
                let pdftoppm = self.require(&["pdftoppm"])?;
                let page = int_option(ID, o, "page", 1, 1, 100_000)?;
                let dpi = int_option(ID, o, "dpi", 150, 36, 600)?;
                let jpeg = job.to.as_str() == "jpeg";
                let mut args: Vec<String> = vec![
                    String::from(if jpeg { "-jpeg" } else { "-png" }),
                    "-r".into(),
                    dpi.to_string(),
                    "-f".into(),
                    page.to_string(),
                    "-l".into(),
                    page.to_string(),
                    "-singlefile".into(),
                ];
                if jpeg {
                    let q = int_option(ID, o, "quality", 90, 1, 100)?;
                    args.push("-jpegopt".into());
                    args.push(format!("quality={q}"));
                }
                args.push(input.to_string_lossy().into_owned());
                // pdftoppm appends the extension itself
                args.push(job.output.with_extension("").to_string_lossy().into_owned());
                run_tool(ctx, ID, ProcessSpec::new(pdftoppm.to_string_lossy()).args(args), None)?;
            }
            "txt" => {
                let pdftotext = self.require(&["pdftotext"])?;
                let mut args: Vec<String> = vec!["-enc".into(), "UTF-8".into()];
                if o.get("layout").map(String::as_str) != Some("false") {
                    args.push("-layout".into());
                }
                if o.contains_key("page") {
                    let page = int_option(ID, o, "page", 1, 1, 100_000)?;
                    args.extend(["-f".into(), page.to_string(), "-l".into(), page.to_string()]);
                }
                args.push(input.to_string_lossy().into_owned());
                args.push(job.output.to_string_lossy().into_owned());
                run_tool(ctx, ID, ProcessSpec::new(pdftotext.to_string_lossy()).args(args), None)?;
            }
            other => return Err(Self::fail(format!("unsupported conversion pdf -> {other}"))),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_ranges_are_validated() {
        assert!(validate_pages("1-3,5,8-z").is_ok());
        assert!(validate_pages("r2-r1").is_ok());
        assert!(validate_pages("").is_err());
        assert!(validate_pages("--evil").is_err());
        assert!(validate_pages("1;rm").is_err());
    }

    #[test]
    fn rotation_angles() {
        assert_eq!(rotation_arg("90").unwrap(), "+90");
        assert_eq!(rotation_arg("+270").unwrap(), "+270");
        assert_eq!(rotation_arg("-90").unwrap(), "-90");
        assert!(rotation_arg("45").is_err());
    }
}
