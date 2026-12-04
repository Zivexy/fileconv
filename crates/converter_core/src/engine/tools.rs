//! Helpers shared by engines that wrap external command-line tools.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::EngineContext;
use crate::error::{ConvError, Result};
use crate::platform::{LineSink, PlatformAdapter, ProcessOutput, ProcessSpec};

/// Finds executables through the platform adapter and caches the answers.
pub struct ToolLocator {
    platform: Arc<dyn PlatformAdapter>,
    cache: Mutex<HashMap<String, Option<PathBuf>>>,
}

impl ToolLocator {
    pub fn new(platform: Arc<dyn PlatformAdapter>) -> Arc<Self> {
        Arc::new(Self {
            platform,
            cache: Mutex::new(HashMap::new()),
        })
    }

    pub fn platform(&self) -> &Arc<dyn PlatformAdapter> {
        &self.platform
    }

    /// `false` on platforms where spawning processes is not possible (Android).
    pub fn can_spawn(&self) -> bool {
        self.platform.info().supports_process_spawn
    }

    pub fn find(&self, name: &str) -> Option<PathBuf> {
        if !self.can_spawn() {
            return None;
        }
        let mut cache = self.cache.lock().ok()?;
        if let Some(hit) = cache.get(name) {
            return hit.clone();
        }
        let found = self.platform.find_executable(name);
        cache.insert(name.to_string(), found.clone());
        found
    }

    pub fn find_any(&self, names: &[&str]) -> Option<PathBuf> {
        names.iter().find_map(|n| self.find(n))
    }

    /// Drops cached lookups (the user may have installed a tool meanwhile).
    pub fn clear(&self) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.clear();
        }
    }

    /// Standard "not available" text for an engine.
    pub fn missing_reason(&self, tools: &str) -> String {
        if self.can_spawn() {
            format!("not found: {tools} (install it or place it next to the application in 'engines/')")
        } else {
            "external tools cannot be started on this platform".to_string()
        }
    }
}

/// Last `max_chars` characters of `s`, trimmed (for error messages).
pub fn tail(s: &str, max_chars: usize) -> String {
    let t = s.trim();
    let count = t.chars().count();
    if count <= max_chars {
        return t.to_string();
    }
    t.chars().skip(count - max_chars).collect()
}

/// Absolute version of `p` without Windows `\\?\` prefixes (unlike `canonicalize`).
pub fn absolute(p: &Path) -> Result<PathBuf> {
    Ok(std::path::absolute(p)?)
}

/// Option values end up as command-line arguments: allow only a conservative
/// character set and never a leading `-`.
pub fn safe_value<'a>(engine: &str, key: &str, value: &'a str) -> Result<&'a str> {
    let ok = !value.is_empty()
        && !value.starts_with('-')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ',' | ':' | '+'));
    if ok {
        Ok(value)
    } else {
        Err(ConvError::EngineFailed {
            engine: engine.into(),
            message: format!("invalid value for option '{key}': '{value}'"),
        })
    }
}

/// Parses an integer option within `min..=max`, falling back to `default`.
pub fn int_option(
    engine: &str,
    options: &std::collections::BTreeMap<String, String>,
    key: &str,
    default: i64,
    min: i64,
    max: i64,
) -> Result<i64> {
    match options.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) {
        None => Ok(default),
        Some(v) => v
            .parse::<i64>()
            .ok()
            .filter(|n| (min..=max).contains(n))
            .ok_or_else(|| ConvError::EngineFailed {
                engine: engine.into(),
                message: format!("option '{key}' must be an integer in {min}..={max}, got '{v}'"),
            }),
    }
}

/// Runs a tool; exit code 0 is success.
pub fn run_tool(
    ctx: &EngineContext<'_>,
    engine: &str,
    spec: ProcessSpec,
    on_line: Option<&LineSink<'_>>,
) -> Result<ProcessOutput> {
    run_tool_codes(ctx, engine, spec, on_line, &[0])
}

/// Runs a tool; any exit code in `ok_codes` counts as success (e.g. qpdf's 3 = warnings).
pub fn run_tool_codes(
    ctx: &EngineContext<'_>,
    engine: &str,
    spec: ProcessSpec,
    on_line: Option<&LineSink<'_>>,
    ok_codes: &[i32],
) -> Result<ProcessOutput> {
    ctx.cancel.check()?;
    let program = spec.program.clone();
    let out = ctx.platform.run_process_streaming(&spec, ctx.cancel, on_line)?;
    if out.timed_out {
        return Err(ConvError::EngineFailed {
            engine: engine.into(),
            message: format!("'{program}' timed out"),
        });
    }
    let ok = out.exit_code.map(|c| ok_codes.contains(&c)).unwrap_or(false);
    if !ok {
        let detail = if out.stderr.trim().is_empty() { &out.stdout } else { &out.stderr };
        return Err(ConvError::EngineFailed {
            engine: engine.into(),
            message: format!(
                "'{program}' exited with {}: {}",
                out.exit_code.map(|c| c.to_string()).unwrap_or_else(|| "signal".into()),
                tail(detail, 600)
            ),
        });
    }
    Ok(out)
}

/// Fails if `path` is missing or empty.
pub fn ensure_output(engine: &str, path: &Path) -> Result<u64> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.len() > 0 => Ok(m.len()),
        _ => Err(ConvError::EngineFailed {
            engine: engine.into(),
            message: "tool finished but produced no output file".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn tail_keeps_last_chars() {
        assert_eq!(tail("  hello world ", 5), "world");
        assert_eq!(tail("short", 50), "short");
        assert_eq!(tail("ééé", 2), "éé");
    }

    #[test]
    fn safe_value_rejects_flags_and_junk() {
        assert!(safe_value("e", "k", "192k").is_ok());
        assert!(safe_value("e", "k", "-vf").is_err());
        assert!(safe_value("e", "k", "a b").is_err());
        assert!(safe_value("e", "k", "").is_err());
    }

    #[test]
    fn int_option_ranges() {
        let mut o = BTreeMap::new();
        assert_eq!(int_option("e", &o, "q", 90, 1, 100).unwrap(), 90);
        o.insert("q".into(), "50".into());
        assert_eq!(int_option("e", &o, "q", 90, 1, 100).unwrap(), 50);
        o.insert("q".into(), "500".into());
        assert!(int_option("e", &o, "q", 90, 1, 100).is_err());
    }
}
