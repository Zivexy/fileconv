//! Quality presets: named bundles of engine options per format category.
//!
//! A request selects one with `quality_preset=<id>`; the converter expands it for
//! every step according to the step's *target* format category. Options given
//! explicitly in the request always win over the preset.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::error::{ConvError, Result};
use crate::format::FormatCategory;

#[derive(Debug, Clone, Serialize)]
pub struct QualityPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub category: FormatCategory,
    pub options: &'static [(&'static str, &'static str)],
}

use FormatCategory::{Audio, Document, Image, Video};

/// Preset ids, best quality first.
pub const PRESET_IDS: [&str; 5] = ["maximum", "high", "balanced", "small", "tiny"];

const PRESETS: &[QualityPreset] = &[
    // ---- images
    QualityPreset { id: "maximum", name: "Maximum", description: "Near-lossless, metadata kept", category: Image,
        options: &[("quality", "98"), ("metadata", "keep")] },
    QualityPreset { id: "high", name: "High", description: "Visually lossless, metadata kept", category: Image,
        options: &[("quality", "92"), ("metadata", "keep")] },
    QualityPreset { id: "balanced", name: "Balanced", description: "Good for sharing: 2560 px, metadata removed", category: Image,
        options: &[("quality", "82"), ("max_size", "2560"), ("metadata", "strip")] },
    QualityPreset { id: "small", name: "Small", description: "Web size: 1600 px", category: Image,
        options: &[("quality", "70"), ("max_size", "1600"), ("metadata", "strip")] },
    QualityPreset { id: "tiny", name: "Tiny", description: "Thumbnails / previews: 1024 px", category: Image,
        options: &[("quality", "55"), ("max_size", "1024"), ("metadata", "strip")] },
    // ---- video
    QualityPreset { id: "maximum", name: "Maximum", description: "Archive quality (CRF 16, slow)", category: Video,
        options: &[("video_crf", "16"), ("preset", "slow"), ("audio_bitrate", "256k"), ("metadata", "keep")] },
    QualityPreset { id: "high", name: "High", description: "CRF 20", category: Video,
        options: &[("video_crf", "20"), ("audio_bitrate", "192k"), ("metadata", "keep")] },
    QualityPreset { id: "balanced", name: "Balanced", description: "CRF 23, at most 1080p", category: Video,
        options: &[("video_crf", "23"), ("max_height", "1080"), ("audio_bitrate", "128k")] },
    QualityPreset { id: "small", name: "Small", description: "CRF 27, at most 720p", category: Video,
        options: &[("video_crf", "27"), ("max_height", "720"), ("audio_bitrate", "96k"), ("metadata", "strip")] },
    QualityPreset { id: "tiny", name: "Tiny", description: "CRF 31, at most 480p", category: Video,
        options: &[("video_crf", "31"), ("max_height", "480"), ("audio_bitrate", "64k"), ("preset", "fast"), ("metadata", "strip")] },
    // ---- audio
    QualityPreset { id: "maximum", name: "Maximum", description: "320 kbit/s", category: Audio, options: &[("audio_bitrate", "320k")] },
    QualityPreset { id: "high", name: "High", description: "256 kbit/s", category: Audio, options: &[("audio_bitrate", "256k")] },
    QualityPreset { id: "balanced", name: "Balanced", description: "192 kbit/s", category: Audio, options: &[("audio_bitrate", "192k")] },
    QualityPreset { id: "small", name: "Small", description: "128 kbit/s", category: Audio, options: &[("audio_bitrate", "128k")] },
    QualityPreset { id: "tiny", name: "Tiny", description: "64 kbit/s, 22 kHz", category: Audio,
        options: &[("audio_bitrate", "64k"), ("sample_rate", "22050")] },
    // ---- documents (PDF compression via Ghostscript)
    QualityPreset { id: "maximum", name: "Maximum", description: "Prepress quality", category: Document, options: &[("quality", "prepress")] },
    QualityPreset { id: "high", name: "High", description: "Print quality", category: Document, options: &[("quality", "printer")] },
    QualityPreset { id: "balanced", name: "Balanced", description: "E-book quality", category: Document, options: &[("quality", "ebook")] },
    QualityPreset { id: "small", name: "Small", description: "Screen quality (72 dpi)", category: Document, options: &[("quality", "screen")] },
    QualityPreset { id: "tiny", name: "Tiny", description: "Screen quality (72 dpi)", category: Document, options: &[("quality", "screen")] },
];

pub fn presets() -> &'static [QualityPreset] {
    PRESETS
}

pub fn preset_for(id: &str, category: FormatCategory) -> Option<&'static QualityPreset> {
    PRESETS.iter().find(|p| p.id == id && p.category == category)
}

/// Adds the options of the `quality_preset` named in `options` (if any) for
/// `category`; keys already present are kept. An id that exists for no category
/// at all is an error, an id that just has no entry for this category is ignored.
pub fn apply_preset(options: &mut BTreeMap<String, String>, category: FormatCategory) -> Result<()> {
    let Some(id) = options.get("quality_preset").cloned().filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    if !PRESETS.iter().any(|p| p.id == id) {
        return Err(ConvError::InvalidRequest(format!(
            "unknown quality preset '{id}' (use one of: {})",
            PRESET_IDS.join(", ")
        )));
    }
    if let Some(p) = preset_for(&id, category) {
        for (k, v) in p.options {
            options.entry((*k).to_string()).or_insert_with(|| (*v).to_string());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_id_exists_for_every_category() {
        for cat in [Image, Video, Audio, Document] {
            for id in PRESET_IDS {
                assert!(preset_for(id, cat).is_some(), "{id} missing for {cat:?}");
            }
        }
    }

    #[test]
    fn explicit_options_win_and_unknown_ids_fail() {
        let mut o = BTreeMap::new();
        o.insert("quality_preset".to_string(), "small".to_string());
        o.insert("quality".to_string(), "99".to_string());
        apply_preset(&mut o, Image).unwrap();
        assert_eq!(o["quality"], "99");
        assert_eq!(o["max_size"], "1600");

        o.insert("quality_preset".to_string(), "nope".to_string());
        assert!(apply_preset(&mut o, Image).is_err());

        let mut none = BTreeMap::new();
        apply_preset(&mut none, Image).unwrap();
        assert!(none.is_empty());
    }
}
