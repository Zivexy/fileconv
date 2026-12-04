//! LibreOffice adapter (headless `soffice --convert-to`).
//!
//! Word processor, spreadsheet and presentation formats, including the legacy
//! `.doc` / `.xls` / `.ppt`; PDF, HTML, plain-text and first-page PNG/JPEG export;
//! office previews.
//!
//! Every conversion runs with its own throw-away profile directory, so several
//! conversions can run in parallel without LibreOffice's single-instance lock.
//! Start-up costs a few seconds.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::engine::tools::{absolute, ensure_output, run_tool, ToolLocator};
use crate::engine::{
    Capability, ConversionEngine, EngineAvailability, EngineContext, EngineDescriptor, EngineJob, EngineKind,
    EngineOutput, ThumbnailCapability, ThumbnailJob,
};
use crate::error::{ConvError, Result};
use crate::platform::{PlatformAdapter, ProcessSpec};

const ID: &str = "libreoffice";
const NAMES: [&str; 3] = ["soffice", "libreoffice", "lowriter"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Writer,
    Calc,
    Impress,
}

fn kind(format: &str) -> Option<Kind> {
    match format {
        "doc" | "docx" | "odt" | "rtf" | "txt" | "html" => Some(Kind::Writer),
        "xls" | "xlsx" | "ods" | "csv" => Some(Kind::Calc),
        "ppt" | "pptx" | "odp" => Some(Kind::Impress),
        _ => None,
    }
}

fn targets(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Writer => &["docx", "odt", "rtf", "txt", "html", "pdf", "epub", "doc", "png", "jpeg"],
        Kind::Calc => &["xlsx", "ods", "xls", "csv", "html", "pdf", "png"],
        Kind::Impress => &["pptx", "odp", "ppt", "pdf", "png", "jpeg"],
    }
}

/// Every `(from, to)` pair LibreOffice is used for.
pub(crate) fn pairs() -> Vec<(&'static str, &'static str)> {
    const SOURCES: [&str; 13] = [
        "doc", "docx", "odt", "rtf", "txt", "html", "xls", "xlsx", "ods", "csv", "ppt", "pptx", "odp",
    ];
    let mut out = Vec::new();
    for from in SOURCES {
        // plain text, HTML and CSV are only interesting as sources for real office formats
        let k = kind(from).expect("listed above");
        for to in targets(k) {
            if *to != from {
                out.push((from, *to));
            }
        }
    }
    out
}

fn extension_for(format: &str) -> &str {
    if format == "jpeg" {
        "jpg"
    } else {
        format
    }
}

/// Argument of `--convert-to` (explicit filters only where the default is wrong).
pub(crate) fn convert_to_arg(to: &str) -> String {
    match to {
        "txt" => "txt:Text".to_string(),
        "csv" => "csv:Text - txt - csv (StarCalc)".to_string(),
        other => extension_for(other).to_string(),
    }
}

/// `/tmp/a b` -> `file:///tmp/a%20b`, `C:\x\y` -> `file:///C:/x/y`
pub(crate) fn file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.' | '~' | ':') {
            encoded.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                encoded.push_str(&format!("%{b:02X}"));
            }
        }
    }
    if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

pub struct LibreOfficeEngine {
    tools: Arc<ToolLocator>,
}

impl LibreOfficeEngine {
    pub fn new(tools: Arc<ToolLocator>) -> Self {
        Self { tools }
    }

    fn fail(message: impl Into<String>) -> ConvError {
        ConvError::EngineFailed {
            engine: ID.into(),
            message: message.into(),
        }
    }

    fn locate(&self) -> Option<PathBuf> {
        if let Some(p) = self.tools.find_any(&NAMES) {
            return Some(p);
        }
        if !self.tools.can_spawn() {
            return None;
        }
        let mut candidates: Vec<PathBuf> = vec![
            "/usr/lib/libreoffice/program/soffice".into(),
            "/usr/lib64/libreoffice/program/soffice".into(),
            "/opt/libreoffice/program/soffice".into(),
            "/snap/bin/libreoffice".into(),
            "/Applications/LibreOffice.app/Contents/MacOS/soffice".into(),
        ];
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(var) {
                candidates.push(PathBuf::from(base).join("LibreOffice").join("program").join("soffice.exe"));
            }
        }
        candidates.into_iter().find(|p| p.is_file())
    }

    /// Converts `input` (format `from`) into `output` (format `to`).
    fn run(&self, ctx: &EngineContext<'_>, input: &Path, from: &str, to: &str, output: &Path) -> Result<()> {
        let soffice = self
            .locate()
            .ok_or_else(|| Self::fail(self.tools.missing_reason("soffice (LibreOffice)")))?;

        // LibreOffice names the result after the input: control both names.
        let work = ctx.temp_dir.join(format!("lo-{}", output.file_stem().and_then(|s| s.to_str()).unwrap_or("job")));
        let outdir = work.join("out");
        fs::create_dir_all(&outdir)?;
        let staged = work.join(format!("input.{}", extension_for(from)));
        fs::copy(absolute(input)?, &staged)?;

        let mut args = vec![
            "--headless".to_string(),
            "--norestore".into(),
            "--nolockcheck".into(),
            "--nologo".into(),
            format!("-env:UserInstallation={}", file_url(&work.join("profile"))),
        ];
        if from == "html" {
            // open HTML as a real Writer document, otherwise Writer/Web has no docx/odt export
            args.push("--infilter=HTML (StarWriter)".into());
        }
        args.push("--convert-to".into());
        args.push(convert_to_arg(to));
        args.push("--outdir".into());
        args.push(outdir.to_string_lossy().into_owned());
        args.push(staged.to_string_lossy().into_owned());

        ctx.progress.report(0.1, Some("LibreOffice is starting"));
        let spec = ProcessSpec::new(soffice.to_string_lossy())
            .args(args)
            .timeout(Duration::from_secs(10 * 60));
        let result = run_tool(ctx, ID, spec, None);
        let produced = outdir.join(format!("input.{}", extension_for(to)));
        let outcome = match result {
            Ok(_) if produced.is_file() => ctx.platform.move_file(&produced, output),
            Ok(out) => Err(Self::fail(format!(
                "LibreOffice produced no output (the file may be corrupt or password protected): {}",
                crate::engine::tools::tail(&format!("{} {}", out.stdout, out.stderr), 300)
            ))),
            Err(e) => Err(e),
        };
        let _ = fs::remove_dir_all(&work);
        outcome
    }
}

impl ConversionEngine for LibreOfficeEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: ID.into(),
            name: "LibreOffice".into(),
            version: None,
            kind: EngineKind::External,
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        if self.locate().is_none() {
            return Vec::new();
        }
        pairs()
            .into_iter()
            .map(|(from, to)| {
                let cost = if matches!(to, "png" | "jpeg") { 60 } else { 30 };
                let mut c = Capability::new(from, to, cost);
                if matches!(to, "pdf" | "txt" | "html" | "csv" | "png" | "jpeg" | "rtf" | "epub") {
                    c = c.lossy();
                }
                c
            })
            .collect()
    }

    fn thumbnail_formats(&self) -> Vec<ThumbnailCapability> {
        if self.locate().is_none() {
            return Vec::new();
        }
        ["doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp"]
            .iter()
            .map(|f| ThumbnailCapability::new(*f, 200)) // slow: tried after everything else
            .collect()
    }

    fn availability(&self, _platform: &dyn PlatformAdapter) -> EngineAvailability {
        if self.locate().is_some() {
            EngineAvailability::Available
        } else {
            EngineAvailability::Unavailable(self.tools.missing_reason("soffice (LibreOffice)"))
        }
    }

    fn refresh(&self) {
        self.tools.clear();
    }

    fn convert(&self, job: &EngineJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        let (from, to) = (job.from.as_str(), job.to.as_str());
        if !pairs().contains(&(from, to)) {
            return Err(Self::fail(format!("unsupported conversion {from} -> {to}")));
        }
        self.run(ctx, &job.input, from, to, &job.output)?;
        let bytes = ensure_output(ID, &job.output)?;
        ctx.progress.report(1.0, None);
        Ok(EngineOutput {
            output: job.output.clone(),
            bytes_written: bytes,
            warnings: Vec::new(),
        })
    }

    fn thumbnail(&self, job: &ThumbnailJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        self.run(ctx, &job.input, job.from.as_str(), "png", &job.output)?;
        let bytes = ensure_output(ID, &job.output)?;
        Ok(EngineOutput {
            output: job.output.clone(),
            bytes_written: bytes,
            warnings: vec!["rendered at the document's native size".into()],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_matrix_is_sane() {
        let p = pairs();
        assert!(p.contains(&("docx", "pdf")));
        assert!(p.contains(&("doc", "docx")));
        assert!(p.contains(&("xlsx", "csv")));
        assert!(p.contains(&("pptx", "pdf")));
        assert!(!p.contains(&("xlsx", "docx")));
        assert!(!p.iter().any(|(f, t)| f == t));
    }

    #[test]
    fn convert_to_filters() {
        assert_eq!(convert_to_arg("pdf"), "pdf");
        assert_eq!(convert_to_arg("jpeg"), "jpg");
        assert_eq!(convert_to_arg("txt"), "txt:Text");
        assert!(convert_to_arg("csv").starts_with("csv:"));
    }

    #[test]
    fn builds_file_urls() {
        assert_eq!(file_url(Path::new("/tmp/a b/p")), "file:///tmp/a%20b/p");
        assert_eq!(file_url(Path::new("C:\\Users\\me\\p")), "file:///C:/Users/me/p");
        assert_eq!(file_url(Path::new("/tmp/é")), "file:///tmp/%C3%A9");
    }
}
