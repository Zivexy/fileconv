//! FFmpeg engine: audio <-> audio, video <-> video, video -> audio, previews.
//!
//! Options (all optional): `audio_bitrate` (e.g. `192k`), `sample_rate`,
//! `video_crf` (0-63), `preset` (x264 preset), `max_height`,
//! `metadata` (`keep` = default | `strip`).
//!
//! Same-format operation `compress` re-encodes with smaller defaults
//! (audio 128k, video CRF 28); for audio -> audio the embedded cover art is kept
//! unless `metadata=strip`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::engine::tools::{absolute, ensure_output, int_option, run_tool, safe_value, ToolLocator};
use crate::engine::{
    Capability, ConversionEngine, EngineAvailability, EngineContext, EngineDescriptor, EngineJob, EngineKind,
    EngineOutput, OperationCapability, ThumbnailCapability, ThumbnailJob,
};
use crate::error::{ConvError, Result};
use crate::format::FormatId;
use crate::platform::{PlatformAdapter, ProcessSpec};
use crate::runtime::CancellationToken;

const ID: &str = "ffmpeg";
const AUDIO: [&str; 6] = ["mp3", "wav", "flac", "ogg", "m4a", "aac"];
const VIDEO: [&str; 5] = ["mp4", "mkv", "webm", "avi", "mov"];
/// Same-format `compress` is offered for these (wav is already uncompressed PCM).
const COMPRESSIBLE: [&str; 9] = ["mp3", "flac", "ogg", "m4a", "aac", "mp4", "mkv", "webm", "mov"];

pub struct FfmpegEngine {
    tools: Arc<ToolLocator>,
}

impl FfmpegEngine {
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

fn is_audio(f: &str) -> bool {
    AUDIO.contains(&f)
}
fn is_video(f: &str) -> bool {
    VIDEO.contains(&f)
}
fn lossy_target(f: &str) -> bool {
    !matches!(f, "wav" | "flac")
}

fn supports(from: &str, to: &str, compress: bool) -> bool {
    if compress {
        return from == to && COMPRESSIBLE.contains(&from);
    }
    from != to && ((is_audio(from) && is_audio(to)) || (is_video(from) && (is_video(to) || is_audio(to))))
}

/// Builds the argument list for one conversion (pure function, unit-tested).
pub(crate) fn build_args(
    input: &Path,
    output: &Path,
    from: &str,
    to: &str,
    operation: Option<&str>,
    options: &BTreeMap<String, String>,
) -> Result<Vec<String>> {
    let compress = match operation {
        None => false,
        Some("compress") => true,
        Some(other) => return Err(FfmpegEngine::fail(format!("unknown operation '{other}'"))),
    };
    if !supports(from, to, compress) {
        return Err(FfmpegEngine::fail(format!("unsupported conversion {from} -> {to}")));
    }
    let strip = options.get("metadata").map(String::as_str) == Some("strip");
    let mut a: Vec<String> = ["-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-nostats", "-progress", "pipe:1", "-i"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    a.push(input.to_string_lossy().into_owned());

    let push = |a: &mut Vec<String>, items: &[&str]| a.extend(items.iter().map(|s| s.to_string()));

    if is_audio(to) {
        // keep embedded cover art when going audio -> audio (not for wav/ogg/aac)
        let keep_cover = !strip && matches!(from, "mp3" | "m4a" | "flac") && matches!(to, "mp3" | "m4a" | "flac");
        if keep_cover {
            push(&mut a, &["-map", "0:a:0", "-map", "0:v:0?", "-c:v", "copy", "-disposition:v", "attached_pic"]);
        } else {
            push(&mut a, &["-vn"]);
        }
        let has_bitrate = options.contains_key("audio_bitrate");
        match to {
            "mp3" => {
                push(&mut a, &["-c:a", "libmp3lame", "-id3v2_version", "3"]);
                if !has_bitrate && !compress {
                    push(&mut a, &["-q:a", "2"]);
                }
            }
            "wav" => push(&mut a, &["-c:a", "pcm_s16le"]),
            "flac" => {
                push(&mut a, &["-c:a", "flac"]);
                if compress {
                    push(&mut a, &["-compression_level", "12"]);
                }
            }
            "ogg" => push(&mut a, &["-c:a", "libvorbis"]),
            "m4a" => push(&mut a, &["-c:a", "aac"]),
            "aac" => push(&mut a, &["-c:a", "aac", "-f", "adts"]),
            _ => unreachable!(),
        }
        if lossy_target(to) {
            if let Some(b) = options.get("audio_bitrate") {
                a.push("-b:a".into());
                a.push(safe_value(ID, "audio_bitrate", b)?.to_string());
            } else if compress {
                push(&mut a, &["-b:a", "128k"]);
            }
        }
        if let Some(r) = options.get("sample_rate") {
            a.push("-ar".into());
            a.push(safe_value(ID, "sample_rate", r)?.to_string());
        }
    } else {
        let crf_default = if to == "webm" {
            32
        } else if compress {
            28
        } else {
            23
        };
        let crf = int_option(ID, options, "video_crf", crf_default, 0, 63)?;
        let preset = options.get("preset").map(String::as_str).unwrap_or("medium");
        let preset = safe_value(ID, "preset", preset)?;
        match to {
            "mp4" | "mov" | "mkv" => {
                push(&mut a, &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-preset"]);
                a.push(preset.to_string());
                a.push("-crf".into());
                a.push(crf.to_string());
                if to == "mp4" {
                    push(&mut a, &["-movflags", "+faststart"]);
                }
            }
            "webm" => {
                push(&mut a, &["-c:v", "libvpx-vp9", "-b:v", "0", "-c:a", "libopus", "-crf"]);
                a.push(crf.to_string());
            }
            "avi" => push(&mut a, &["-c:v", "mpeg4", "-q:v", "4", "-c:a", "libmp3lame"]),
            _ => unreachable!(),
        }
        if let Some(b) = options.get("audio_bitrate") {
            a.push("-b:a".into());
            a.push(safe_value(ID, "audio_bitrate", b)?.to_string());
        }
        if options.contains_key("max_height") {
            let h = int_option(ID, options, "max_height", 0, 16, 8640)?;
            a.push("-vf".into());
            a.push(format!("scale=-2:min({h}\\,ih)"));
        }
    }
    if strip {
        push(&mut a, &["-map_metadata", "-1", "-map_chapters", "-1"]);
    }
    a.push(output.to_string_lossy().into_owned());
    Ok(a)
}

/// `out_time_us=1234567` / `out_time_ms=1234567` (both microseconds) -> seconds.
pub(crate) fn parse_progress_line(line: &str) -> Option<f64> {
    let (key, value) = line.trim().split_once('=')?;
    if key == "out_time_us" || key == "out_time_ms" {
        let micros: f64 = value.trim().parse().ok()?;
        return Some((micros / 1_000_000.0).max(0.0));
    }
    None
}

/// Arguments for a single preview frame whose longest side is at most `max_size`.
pub(crate) fn thumbnail_args(input: &Path, output: &Path, at_seconds: f64, max_size: u32) -> Vec<String> {
    let n = max_size;
    let filter = format!("scale='if(gt(iw,ih),min({n},iw),-2)':'if(gt(iw,ih),-2,min({n},ih))'");
    let mut a: Vec<String> = ["-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-ss"].iter().map(|s| s.to_string()).collect();
    a.push(format!("{at_seconds:.3}"));
    a.push("-i".into());
    a.push(input.to_string_lossy().into_owned());
    a.extend(["-frames:v", "1", "-an", "-vf"].iter().map(|s| s.to_string()));
    a.push(filter);
    if output.extension().and_then(|e| e.to_str()) == Some("jpg") {
        a.extend(["-q:v", "4"].iter().map(|s| s.to_string()));
    }
    a.push(output.to_string_lossy().into_owned());
    a
}

impl ConversionEngine for FfmpegEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: ID.into(),
            name: "FFmpeg".into(),
            version: None,
            kind: EngineKind::External,
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        if self.tools.find("ffmpeg").is_none() {
            return Vec::new();
        }
        let mut caps = Vec::new();
        let mut add = |from: &str, to: &str, cost: u32| {
            let mut c = Capability::new(from, to, cost);
            if lossy_target(to) {
                c = c.lossy();
            }
            caps.push(c);
        };
        for a in AUDIO {
            for b in AUDIO {
                if a != b {
                    add(a, b, 10);
                }
            }
        }
        for v in VIDEO {
            for w in VIDEO {
                if v != w {
                    add(v, w, 40);
                }
            }
            for a in AUDIO {
                add(v, a, 15);
            }
        }
        caps
    }

    fn operations(&self) -> Vec<OperationCapability> {
        if self.tools.find("ffmpeg").is_none() {
            return Vec::new();
        }
        COMPRESSIBLE
            .iter()
            .map(|f| OperationCapability {
                format: FormatId::new(f),
                name: "compress".into(),
                description: "Re-encode with smaller defaults. Options: audio_bitrate, video_crf, max_height, metadata".into(),
                cost: if is_video(f) { 40 } else { 10 },
            })
            .collect()
    }

    fn thumbnail_formats(&self) -> Vec<ThumbnailCapability> {
        if self.tools.find("ffmpeg").is_none() {
            return Vec::new();
        }
        VIDEO.iter().map(|f| ThumbnailCapability::new(*f, 30)).collect()
    }

    fn availability(&self, _platform: &dyn PlatformAdapter) -> EngineAvailability {
        if self.tools.find("ffmpeg").is_some() {
            EngineAvailability::Available
        } else {
            EngineAvailability::Unavailable(self.tools.missing_reason("ffmpeg"))
        }
    }

    fn refresh(&self) {
        self.tools.clear();
    }

    fn convert(&self, job: &EngineJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        let ffmpeg = self
            .tools
            .find("ffmpeg")
            .ok_or_else(|| Self::fail(self.tools.missing_reason("ffmpeg")))?;
        let input = absolute(&job.input)?;
        let args = build_args(
            &input,
            &job.output,
            job.from.as_str(),
            job.to.as_str(),
            job.operation.as_deref(),
            &job.options,
        )?;

        let duration = self.probe_duration(&input, ctx.cancel);
        ctx.progress.report(0.0, Some("ffmpeg started"));

        let progress = ctx.progress;
        let on_line = move |line: &str| {
            if let (Some(done), Some(total)) = (parse_progress_line(line), duration) {
                if total > 0.0 {
                    progress.report(((done / total) as f32).clamp(0.0, 0.99), None);
                }
            }
        };

        let spec = ProcessSpec::new(ffmpeg.to_string_lossy()).args(args);
        run_tool(ctx, ID, spec, Some(&on_line))?;
        let bytes = ensure_output(ID, &job.output)?;
        ctx.progress.report(1.0, Some("ffmpeg finished"));
        Ok(EngineOutput {
            output: job.output.clone(),
            bytes_written: bytes,
            warnings: Vec::new(),
        })
    }

    fn thumbnail(&self, job: &ThumbnailJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        let ffmpeg = self
            .tools
            .find("ffmpeg")
            .ok_or_else(|| Self::fail(self.tools.missing_reason("ffmpeg")))?;
        let input = absolute(&job.input)?;
        // a frame at 10% of the clip (at most 10 s in) usually avoids black intro frames
        let at = self.probe_duration(&input, ctx.cancel).map(|d| (d * 0.1).clamp(0.0, 10.0)).unwrap_or(0.0);
        for seek in [at, 0.0] {
            let args = thumbnail_args(&input, &job.output, seek, job.max_size);
            let spec = ProcessSpec::new(ffmpeg.to_string_lossy()).args(args).timeout(Duration::from_secs(60));
            match run_tool(ctx, ID, spec, None) {
                Ok(_) => {}
                Err(ConvError::Cancelled) => return Err(ConvError::Cancelled),
                Err(e) if seek == 0.0 => return Err(e),
                Err(_) => continue, // seeking past the end: retry from the start
            }
            if let Ok(bytes) = ensure_output(ID, &job.output) {
                return Ok(EngineOutput { output: job.output.clone(), bytes_written: bytes, warnings: Vec::new() });
            }
        }
        Err(Self::fail("could not extract a frame"))
    }
}

impl FfmpegEngine {
    /// Duration in seconds via `ffprobe` (progress is indeterminate without it).
    fn probe_duration(&self, input: &Path, cancel: &CancellationToken) -> Option<f64> {
        let ffprobe = self.tools.find("ffprobe")?;
        let spec = ProcessSpec::new(ffprobe.to_string_lossy())
            .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=noprint_wrappers=1:nokey=1"])
            .arg(input.to_string_lossy())
            .timeout(Duration::from_secs(20));
        let out = self.tools.platform().run_process(&spec, cancel).ok()?;
        out.stdout.trim().lines().next()?.trim().parse::<f64>().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn opts(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn args(from: &str, to: &str, op: Option<&str>, o: &[(&str, &str)]) -> Result<Vec<String>> {
        build_args(&PathBuf::from("/in/a"), &PathBuf::from("/out/b"), from, to, op, &opts(o))
    }

    fn has(a: &[String], pair: [&str; 2]) -> bool {
        a.windows(2).any(|w| w == pair)
    }

    #[test]
    fn audio_args() {
        let a = args("wav", "mp3", None, &[]).unwrap();
        assert!(has(&a, ["-c:a", "libmp3lame"]));
        assert!(has(&a, ["-q:a", "2"]));
        assert!(a.contains(&"-vn".to_string())); // wav has no cover art to keep
        assert_eq!(a.last().unwrap(), "/out/b");

        let a = args("wav", "mp3", None, &[("audio_bitrate", "192k")]).unwrap();
        assert!(has(&a, ["-b:a", "192k"]));
        assert!(!a.contains(&"-q:a".to_string()));

        let a = args("mp3", "flac", None, &[("audio_bitrate", "192k")]).unwrap();
        assert!(!a.contains(&"-b:a".to_string())); // meaningless for lossless targets
    }

    #[test]
    fn video_args_and_validation() {
        let a = args("mkv", "mp4", None, &[("video_crf", "20"), ("max_height", "720")]).unwrap();
        assert!(has(&a, ["-crf", "20"]));
        assert!(a.contains(&"scale=-2:min(720\\,ih)".to_string()));
        assert!(has(&a, ["-movflags", "+faststart"]));

        assert!(args("mkv", "mp4", None, &[("video_crf", "99")]).is_err());
        assert!(args("mkv", "mp4", None, &[("preset", "-evil")]).is_err());
        assert!(args("mp3", "mp4", None, &[]).is_err());
        assert!(args("mp4", "mp4", None, &[]).is_err());
    }

    #[test]
    fn video_to_audio_drops_video_stream() {
        let a = args("mp4", "m4a", None, &[]).unwrap();
        assert!(a.contains(&"-vn".to_string()));
    }

    #[test]
    fn metadata_and_cover_art() {
        let keep = args("flac", "mp3", None, &[]).unwrap();
        assert!(has(&keep, ["-map", "0:v:0?"]));
        assert!(has(&keep, ["-id3v2_version", "3"]));
        assert!(!keep.contains(&"-map_metadata".to_string()));

        let strip = args("flac", "mp3", None, &[("metadata", "strip")]).unwrap();
        assert!(strip.contains(&"-vn".to_string()));
        assert!(has(&strip, ["-map_metadata", "-1"]));
    }

    #[test]
    fn compress_operation() {
        let a = args("mp3", "mp3", Some("compress"), &[]).unwrap();
        assert!(has(&a, ["-b:a", "128k"]));
        assert!(!a.contains(&"-q:a".to_string()));
        let v = args("mp4", "mp4", Some("compress"), &[]).unwrap();
        assert!(has(&v, ["-crf", "28"]));
        assert!(args("wav", "wav", Some("compress"), &[]).is_err());
        assert!(args("mp4", "mkv", Some("compress"), &[]).is_err());
        assert!(args("mp4", "mp4", Some("explode"), &[]).is_err());
    }

    #[test]
    fn parses_progress_and_thumbnail_args() {
        assert_eq!(parse_progress_line("out_time_us=2500000"), Some(2.5));
        assert_eq!(parse_progress_line("frame=12"), None);
        let t = thumbnail_args(Path::new("/v.mp4"), Path::new("/t.jpg"), 3.0, 256);
        assert!(has(&t, ["-ss", "3.000"]));
        assert!(has(&t, ["-q:v", "4"]));
        assert!(t.iter().any(|a| a.starts_with("scale='if(gt(iw,ih),min(256,iw)")));
    }
}
