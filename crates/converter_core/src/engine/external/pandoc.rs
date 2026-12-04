//! Pandoc adapter: markup and document formats (md, html, docx, odt, epub, rtf,
//! LaTeX, reStructuredText, plain text).
//!
//! Readers and writers are discovered from `pandoc --list-input-formats` /
//! `--list-output-formats`, so the engine adapts to the installed version.
//!
//! Options: `standalone` (`false` disables, html/tex only), `toc` (`true`),
//! `wrap` (`none` | `auto` | `preserve`, default `none`), `embed_resources`
//! (`false` disables; html only: images/CSS are inlined).

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::engine::tools::{absolute, ensure_output, run_tool, safe_value, ToolLocator};
use crate::engine::{
    Capability, ConversionEngine, EngineAvailability, EngineContext, EngineDescriptor, EngineJob, EngineKind,
    EngineOutput,
};
use crate::error::{ConvError, Result};
use crate::platform::{PlatformAdapter, ProcessSpec};
use crate::runtime::CancellationToken;

const ID: &str = "pandoc";

/// (our format id, pandoc reader name, pandoc writer name); empty = not available in that direction.
const FORMATS: &[(&str, &str, &str)] = &[
    ("md", "markdown", "gfm"),
    ("html", "html", "html"),
    ("docx", "docx", "docx"),
    ("odt", "odt", "odt"),
    ("epub", "epub", "epub"),
    ("rtf", "rtf", "rtf"),
    ("tex", "latex", "latex"),
    ("rst", "rst", "rst"),
    ("txt", "", "plain"),
];

#[derive(Debug, Clone, Default)]
pub(crate) struct Probe {
    pub readers: HashSet<String>,
    pub writers: HashSet<String>,
    pub version: Option<(u32, u32)>,
}

/// First line of `pandoc --version`: `pandoc 3.1.9` -> `(3, 1)`.
pub(crate) fn parse_version(text: &str) -> Option<(u32, u32)> {
    let line = text.lines().next()?;
    let ver = line.split_whitespace().nth(1)?;
    let mut parts = ver.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

fn parse_list(text: &str) -> HashSet<String> {
    text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

pub struct PandocEngine {
    tools: Arc<ToolLocator>,
    probe: Mutex<Option<Probe>>,
}

impl PandocEngine {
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
        let exe = self.tools.find("pandoc")?;
        let mut guard = self.probe.lock().ok()?;
        if let Some(p) = guard.as_ref() {
            return Some(p.clone());
        }
        let platform = self.tools.platform();
        let cancel = CancellationToken::new();
        let ask = |flag: &str| {
            let spec = ProcessSpec::new(exe.to_string_lossy()).arg(flag).timeout(Duration::from_secs(20));
            platform.run_process(&spec, &cancel).ok().filter(|o| o.success).map(|o| o.stdout)
        };
        let probe = Probe {
            readers: ask("--list-input-formats").map(|t| parse_list(&t)).unwrap_or_default(),
            writers: ask("--list-output-formats").map(|t| parse_list(&t)).unwrap_or_default(),
            version: ask("--version").and_then(|t| parse_version(&t)),
        };
        *guard = Some(probe.clone());
        Some(probe)
    }
}

fn reader_of(format: &str) -> Option<&'static str> {
    FORMATS.iter().find(|(f, r, _)| *f == format && !r.is_empty()).map(|(_, r, _)| *r)
}
fn writer_of(format: &str) -> Option<&'static str> {
    FORMATS.iter().find(|(f, _, w)| *f == format && !w.is_empty()).map(|(_, _, w)| *w)
}

/// Arguments for one conversion (pure function, unit-tested).
pub(crate) fn build_args(
    input: &str,
    output: &str,
    from: &str,
    to: &str,
    options: &BTreeMap<String, String>,
    version: Option<(u32, u32)>,
) -> Result<Vec<String>> {
    let reader = reader_of(from).ok_or_else(|| PandocEngine::fail(format!("pandoc cannot read {from}")))?;
    let writer = writer_of(to).ok_or_else(|| PandocEngine::fail(format!("pandoc cannot write {to}")))?;
    let flag = |key: &str, default: bool| options.get(key).map(|v| v != "false").unwrap_or(default);

    let mut a: Vec<String> = vec!["-f".into(), reader.into(), "-t".into(), writer.into(), "-o".into(), output.into()];
    if matches!(to, "html" | "tex") && flag("standalone", true) {
        a.push("--standalone".into());
        if to == "html" && flag("embed_resources", true) {
            // `--embed-resources` replaced `--self-contained` in pandoc 2.19
            let modern = version.map(|v| v >= (2, 19)).unwrap_or(true);
            a.push(String::from(if modern { "--embed-resources" } else { "--self-contained" }));
        }
    }
    if options.get("toc").map(String::as_str) == Some("true") {
        a.push("--toc".into());
    }
    let wrap = options.get("wrap").map(String::as_str).unwrap_or("none");
    a.push(format!("--wrap={}", safe_value(ID, "wrap", wrap)?));
    a.push(input.into());
    Ok(a)
}

impl ConversionEngine for PandocEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: ID.into(),
            name: "Pandoc".into(),
            version: None,
            kind: EngineKind::External,
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        let Some(probe) = self.probe() else {
            return Vec::new();
        };
        let mut caps = Vec::new();
        for (from, reader, _) in FORMATS {
            if reader.is_empty() || !probe.readers.contains(*reader) {
                continue;
            }
            for (to, _, writer) in FORMATS {
                if writer.is_empty() || from == to || !probe.writers.contains(*writer) {
                    continue;
                }
                let mut c = Capability::new(*from, *to, 10);
                if matches!(*to, "md" | "txt" | "rst" | "tex") {
                    c = c.lossy();
                }
                caps.push(c);
            }
        }
        caps
    }

    fn availability(&self, _platform: &dyn PlatformAdapter) -> EngineAvailability {
        if self.tools.find("pandoc").is_some() {
            EngineAvailability::Available
        } else {
            EngineAvailability::Unavailable(self.tools.missing_reason("pandoc"))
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
        let pandoc = self
            .tools
            .find("pandoc")
            .ok_or_else(|| Self::fail(self.tools.missing_reason("pandoc")))?;
        let probe = self.probe().unwrap_or_default();
        let input = absolute(&job.input)?;
        let args = build_args(
            &input.to_string_lossy(),
            &job.output.to_string_lossy(),
            job.from.as_str(),
            job.to.as_str(),
            &job.options,
            probe.version,
        )?;
        ctx.progress.report(0.1, Some("pandoc"));
        let spec = ProcessSpec::new(pandoc.to_string_lossy()).args(args).timeout(Duration::from_secs(5 * 60));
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

    fn opts(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn parses_versions_and_lists() {
        assert_eq!(parse_version("pandoc 3.1.9\nFeatures: +server"), Some((3, 1)));
        assert_eq!(parse_version("pandoc 2.9.2.1"), Some((2, 9)));
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_list("markdown\nhtml\n\n docx \n").len(), 3);
    }

    #[test]
    fn builds_arguments() {
        let a = build_args("/in.docx", "/out.html", "docx", "html", &opts(&[]), Some((3, 1))).unwrap();
        assert_eq!(&a[..6], ["-f", "docx", "-t", "html", "-o", "/out.html"]);
        assert!(a.contains(&"--standalone".to_string()));
        assert!(a.contains(&"--embed-resources".to_string()));
        assert_eq!(a.last().unwrap(), "/in.docx");

        let old = build_args("/i", "/o", "docx", "html", &opts(&[]), Some((2, 9))).unwrap();
        assert!(old.contains(&"--self-contained".to_string()));

        let md = build_args("/i", "/o", "html", "md", &opts(&[("toc", "true"), ("wrap", "auto")]), None).unwrap();
        assert!(md.contains(&"-t".to_string()) && md.contains(&"gfm".to_string()));
        assert!(md.contains(&"--toc".to_string()));
        assert!(md.contains(&"--wrap=auto".to_string()));
        assert!(!md.contains(&"--standalone".to_string()));

        assert!(build_args("/i", "/o", "txt", "md", &opts(&[]), None).is_err()); // no plain-text reader
        assert!(build_args("/i", "/o", "md", "html", &opts(&[("wrap", "-x")]), None).is_err());
    }
}
