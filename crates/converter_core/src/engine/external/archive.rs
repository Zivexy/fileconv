//! Archive engine on top of 7-Zip: zip <-> 7z <-> tar, tar <-> gz.
//!
//! Conversion extracts into a scratch directory and packs it again (so any
//! source/target pair works). `tar -> gz` and `gz -> tar` are direct.
//!
//! Options: `level` (0-9 compression level, default 5).
//! Encrypted archives are not supported (no password is passed on command lines).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::engine::tools::{absolute, ensure_output, int_option, run_tool_codes, ToolLocator};
use crate::engine::{
    Capability, ConversionEngine, EngineAvailability, EngineContext, EngineDescriptor, EngineJob, EngineKind,
    EngineOutput,
};
use crate::error::{ConvError, Result};
use crate::platform::{PlatformAdapter, ProcessSpec};

const ID: &str = "7zip";
const NAMES: [&str; 3] = ["7zz", "7z", "7za"];
/// 7-Zip exit code 1 = warning (e.g. some files were locked); output is still usable.
const OK_CODES: [i32; 2] = [0, 1];

const PAIRS: [(&str, &str); 8] = [
    ("zip", "7z"),
    ("7z", "zip"),
    ("zip", "tar"),
    ("tar", "zip"),
    ("7z", "tar"),
    ("tar", "7z"),
    ("tar", "gz"),
    ("gz", "tar"),
];

pub struct ArchiveEngine {
    tools: Arc<ToolLocator>,
}

impl ArchiveEngine {
    pub fn new(tools: Arc<ToolLocator>) -> Self {
        Self { tools }
    }

    fn fail(message: impl Into<String>) -> ConvError {
        ConvError::EngineFailed {
            engine: ID.into(),
            message: message.into(),
        }
    }
}

fn type_flag(format: &str) -> Option<&'static str> {
    match format {
        "zip" => Some("-tzip"),
        "7z" => Some("-t7z"),
        "tar" => Some("-ttar"),
        "gz" => Some("-tgzip"),
        _ => None,
    }
}

/// `"  42% 3 + foo"` -> `0.42`
pub(crate) fn parse_percent(line: &str) -> Option<f32> {
    let t = line.trim_start();
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || !t[digits.len()..].starts_with('%') {
        return None;
    }
    digits.parse::<f32>().ok().map(|p| (p / 100.0).clamp(0.0, 1.0))
}

/// Removes symlinks from an extracted tree (they could point outside of it) and
/// returns how many were removed.
fn strip_symlinks(dir: &Path) -> Result<usize> {
    let mut removed = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            fs::remove_file(&path).or_else(|_| fs::remove_dir(&path))?;
            removed += 1;
        } else if meta.is_dir() {
            removed += strip_symlinks(&path)?;
        }
    }
    Ok(removed)
}

fn first_file(dir: &Path) -> Result<Option<PathBuf>> {
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        if e.file_type()?.is_file() {
            return Ok(Some(e.path()));
        }
    }
    Ok(None)
}

impl ConversionEngine for ArchiveEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: ID.into(),
            name: "7-Zip".into(),
            version: None,
            kind: EngineKind::External,
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        if self.tools.find_any(&NAMES).is_none() {
            return Vec::new();
        }
        PAIRS.iter().map(|(f, t)| Capability::new(*f, *t, 20)).collect()
    }

    fn availability(&self, _platform: &dyn PlatformAdapter) -> EngineAvailability {
        if self.tools.find_any(&NAMES).is_some() {
            EngineAvailability::Available
        } else {
            EngineAvailability::Unavailable(self.tools.missing_reason("7zz / 7z / 7za"))
        }
    }

    fn refresh(&self) {
        self.tools.clear();
    }

    fn convert(&self, job: &EngineJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        let (from, to) = (job.from.as_str(), job.to.as_str());
        if !PAIRS.contains(&(from, to)) {
            return Err(Self::fail(format!("unsupported conversion {from} -> {to}")));
        }
        let sevenzip = self
            .tools
            .find_any(&NAMES)
            .ok_or_else(|| Self::fail(self.tools.missing_reason("7zz / 7z / 7za")))?;
        let program = sevenzip.to_string_lossy().into_owned();
        let level = int_option(ID, &job.options, "level", 5, 0, 9)?;
        let input = absolute(&job.input)?;
        let output = absolute(&job.output)?;
        let mut warnings = Vec::new();

        let progress = ctx.progress;
        let phase = |base: f32, span: f32| {
            move |line: &str| {
                if let Some(p) = parse_percent(line) {
                    progress.report(base + span * p, None);
                }
            }
        };

        // tar -> gz: gzip the tar file itself.
        if (from, to) == ("tar", "gz") {
            let on_line = phase(0.0, 1.0);
            let spec = ProcessSpec::new(&program).args([
                "a".to_string(),
                "-tgzip".into(),
                format!("-mx={level}"),
                "-y".into(),
                "-bsp1".into(),
                "-bso0".into(),
                "--".into(),
                output.to_string_lossy().into_owned(),
                input.to_string_lossy().into_owned(),
            ]);
            run_tool_codes(ctx, ID, spec, Some(&on_line), &OK_CODES)?;
            let bytes = ensure_output(ID, &job.output)?;
            return Ok(EngineOutput { output: job.output.clone(), bytes_written: bytes, warnings });
        }

        // everything else starts with an extraction
        let extract_dir = ctx.temp_dir.join(format!("extract-{}", job.to));
        fs::create_dir_all(&extract_dir)?;
        let direct = (from, to) == ("gz", "tar");
        let extract_span = if direct { 1.0 } else { 0.5 };
        {
            let on_line = phase(0.0, extract_span);
            let spec = ProcessSpec::new(&program).args([
                "x".to_string(),
                "-y".into(),
                "-aoa".into(),
                "-bsp1".into(),
                "-bso0".into(),
                format!("-o{}", extract_dir.to_string_lossy()),
                "--".into(),
                input.to_string_lossy().into_owned(),
            ]);
            run_tool_codes(ctx, ID, spec, Some(&on_line), &OK_CODES)?;
        }
        let removed = strip_symlinks(&extract_dir)?;
        if removed > 0 {
            warnings.push(format!("{removed} symbolic link(s) were not preserved"));
        }
        ctx.cancel.check()?;

        if direct {
            // gz contained the tar: it already is our result.
            let tar = first_file(&extract_dir)?
                .ok_or_else(|| Self::fail("the gzip archive is empty"))?;
            fs::copy(&tar, &output)?;
        } else {
            let flag = type_flag(to).ok_or_else(|| Self::fail(format!("unsupported target {to}")))?;
            let on_line = phase(0.5, 0.5);
            let mut spec = ProcessSpec::new(&program).args([
                "a".to_string(),
                flag.into(),
                format!("-mx={level}"),
                "-y".into(),
                "-bsp1".into(),
                "-bso0".into(),
                "--".into(),
                output.to_string_lossy().into_owned(),
                "*".into(),
            ]);
            spec.working_dir = Some(extract_dir.clone());
            run_tool_codes(ctx, ID, spec, Some(&on_line), &OK_CODES)?;
        }

        let bytes = ensure_output(ID, &job.output)?;
        let _ = fs::remove_dir_all(&extract_dir);
        Ok(EngineOutput { output: job.output.clone(), bytes_written: bytes, warnings })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_percent_lines() {
        assert_eq!(parse_percent(" 42% 3 + foo.txt"), Some(0.42));
        assert_eq!(parse_percent("100%"), Some(1.0));
        assert_eq!(parse_percent("Everything is Ok"), None);
        assert_eq!(parse_percent("12 files"), None);
    }

    #[test]
    fn symlinks_are_removed() {
        #[cfg(unix)]
        {
            let tmp = tempfile::tempdir().unwrap();
            fs::write(tmp.path().join("real.txt"), "x").unwrap();
            fs::create_dir(tmp.path().join("sub")).unwrap();
            std::os::unix::fs::symlink("/etc/passwd", tmp.path().join("sub/evil")).unwrap();
            assert_eq!(strip_symlinks(tmp.path()).unwrap(), 1);
            assert!(!tmp.path().join("sub/evil").exists());
            assert!(tmp.path().join("real.txt").exists());
        }
    }
}
