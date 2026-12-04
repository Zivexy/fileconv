//! Content-based format detection with extension fallback.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{FormatCategory, FormatId, FormatInfo, FormatRegistry};
use crate::error::{ConvError, Result};

/// How many leading bytes are inspected.
pub const HEAD_LEN: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Confidence {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DetectionMethod {
    /// Matched a binary signature.
    MagicBytes,
    /// Looked inside a ZIP-based container (OOXML, ODF, EPUB).
    Container,
    /// Text content heuristics.
    TextHeuristic,
    /// File extension only.
    Extension,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectionResult {
    pub format: FormatId,
    pub confidence: Confidence,
    pub method: DetectionMethod,
    pub mime_type: Option<String>,
}

#[derive(Clone)]
pub struct FormatDetector {
    registry: Arc<FormatRegistry>,
}

impl FormatDetector {
    pub fn new(registry: Arc<FormatRegistry>) -> Self {
        Self { registry }
    }

    pub fn detect_path(&self, path: &Path) -> Result<DetectionResult> {
        let mut head = Vec::with_capacity(HEAD_LEN);
        File::open(path)?.take(HEAD_LEN as u64).read_to_end(&mut head)?;
        let ext = path.extension().and_then(|e| e.to_str());
        self.detect_bytes(&head, ext)
            .ok_or_else(|| ConvError::DetectionFailed(path.display().to_string()))
    }

    /// `head` – leading bytes of the file; `ext_hint` – extension without dot.
    pub fn detect_bytes(&self, head: &[u8], ext_hint: Option<&str>) -> Option<DetectionResult> {
        if let Some((id, confidence)) = sniff_ole(head, ext_hint) {
            if let Some(r) = self.result_for_id(id, confidence, DetectionMethod::Container) {
                return Some(r);
            }
        }
        if let Some((id, method)) = sniff_signature(head) {
            if let Some(r) = self.result_for_id(id, Confidence::High, method) {
                return Some(r);
            }
        }

        let ext_format = ext_hint.and_then(|e| self.registry.by_extension(e));

        if is_probably_text(head) {
            if let Some(id) = sniff_text(head) {
                if let Some(r) = self.result_for_id(id, Confidence::Medium, DetectionMethod::TextHeuristic) {
                    return Some(r);
                }
            }
            if let Some(f) = ext_format {
                if f.category == FormatCategory::Text {
                    return Some(Self::result_for_info(f, Confidence::Medium, DetectionMethod::TextHeuristic));
                }
            }
            return self.result_for_id("txt", Confidence::Low, DetectionMethod::TextHeuristic);
        }

        ext_format.map(|f| Self::result_for_info(f, Confidence::Low, DetectionMethod::Extension))
    }

    fn result_for_id(&self, id: &str, confidence: Confidence, method: DetectionMethod) -> Option<DetectionResult> {
        self.registry
            .get(&FormatId::new(id))
            .map(|info| Self::result_for_info(info, confidence, method))
    }

    fn result_for_info(info: &FormatInfo, confidence: Confidence, method: DetectionMethod) -> DetectionResult {
        DetectionResult {
            format: info.id.clone(),
            confidence,
            method,
            mime_type: info.mime_types.first().cloned(),
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn sniff_signature(h: &[u8]) -> Option<(&'static str, DetectionMethod)> {
    use DetectionMethod::{Container, MagicBytes};
    let magic = |id: &'static str| Some((id, MagicBytes));

    if h.starts_with(b"\x89PNG\r\n\x1a\n") {
        return magic("png");
    }
    if h.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return magic("jpeg");
    }
    if h.starts_with(b"GIF87a") || h.starts_with(b"GIF89a") {
        return magic("gif");
    }
    if h.len() >= 14 && h.starts_with(b"BM") && h[6..10] == [0, 0, 0, 0] {
        return magic("bmp");
    }
    if h.starts_with(b"II*\0") || h.starts_with(b"MM\0*") {
        return magic("tiff");
    }
    if h.starts_with(b"%PDF-") {
        return magic("pdf");
    }
    if h.starts_with(b"{\\rtf") {
        return magic("rtf");
    }
    if h.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
        return magic("7z");
    }
    if h.starts_with(&[0x1F, 0x8B]) {
        return magic("gz");
    }
    if h.starts_with(b"fLaC") {
        return magic("flac");
    }
    if h.starts_with(b"OggS") {
        return magic("ogg");
    }
    if h.starts_with(b"ID3") {
        return magic("mp3");
    }
    if h.len() >= 2 && h[0] == 0xFF {
        if h[1] & 0xF6 == 0xF0 {
            return magic("aac"); // ADTS
        }
        if h[1] & 0xE0 == 0xE0 && h[1] & 0x06 != 0 {
            return magic("mp3"); // MPEG audio frame sync
        }
    }
    if h.len() >= 12 && &h[0..4] == b"RIFF" {
        match &h[8..12] {
            b"WEBP" => return magic("webp"),
            b"WAVE" => return magic("wav"),
            b"AVI " => return magic("avi"),
            _ => {}
        }
    }
    if h.len() >= 12 && &h[4..8] == b"ftyp" {
        return match &h[8..12] {
            b"M4A " | b"M4B " => magic("m4a"),
            b"heic" | b"heix" | b"heim" | b"heis" | b"mif1" | b"msf1" => magic("heic"),
            b"avif" | b"avis" => magic("avif"),
            b"qt  " => magic("mov"),
            _ => magic("mp4"),
        };
    }
    if h.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        let probe = &h[..h.len().min(64)];
        return magic(if contains(probe, b"webm") { "webm" } else { "mkv" });
    }
    if h.len() >= 262 && &h[257..262] == b"ustar" {
        return magic("tar");
    }
    if h.starts_with(b"PK\x03\x04") {
        let early = &h[..h.len().min(4096)];
        let id = if contains(early, b"application/epub+zip") {
            "epub"
        } else if contains(early, b"application/vnd.oasis.opendocument.text") {
            "odt"
        } else if contains(early, b"application/vnd.oasis.opendocument.spreadsheet") {
            "ods"
        } else if contains(early, b"application/vnd.oasis.opendocument.presentation") {
            "odp"
        } else if contains(h, b"word/") {
            "docx"
        } else if contains(h, b"xl/") {
            "xlsx"
        } else if contains(h, b"ppt/") {
            "pptx"
        } else {
            "zip"
        };
        return Some((id, Container));
    }
    None
}

const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

/// Legacy Office files share one container (OLE2). The stream names, stored as
/// UTF-16, tell Word, Excel and PowerPoint apart; otherwise the extension decides.
fn sniff_ole(h: &[u8], ext_hint: Option<&str>) -> Option<(&'static str, Confidence)> {
    if !h.starts_with(&OLE_MAGIC) {
        return None;
    }
    if contains(h, &utf16le("WordDocument")) {
        return Some(("doc", Confidence::High));
    }
    if contains(h, &utf16le("PowerPoint Document")) {
        return Some(("ppt", Confidence::High));
    }
    if contains(h, &utf16le("Workbook")) || contains(h, &utf16le("Book")) {
        return Some(("xls", Confidence::High));
    }
    match ext_hint.map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("doc") => Some(("doc", Confidence::Medium)),
        Some("xls") => Some(("xls", Confidence::Medium)),
        Some("ppt") => Some(("ppt", Confidence::Medium)),
        _ => None,
    }
}

/// Heuristic: no NUL bytes, valid UTF-8 (a truncated trailing char is fine),
/// and very few control characters.
fn is_probably_text(h: &[u8]) -> bool {
    if h.is_empty() || h.contains(&0) {
        return false;
    }
    match std::str::from_utf8(h) {
        Ok(_) => {}
        Err(e) if e.error_len().is_none() && e.valid_up_to() > 0 => {}
        Err(_) => return false,
    }
    let control = h
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0C | 0x1B))
        .count();
    control * 100 <= h.len()
}

fn sniff_text(h: &[u8]) -> Option<&'static str> {
    let sample = String::from_utf8_lossy(&h[..h.len().min(2048)]).to_ascii_lowercase();
    let t = sample.trim_start_matches('\u{feff}').trim_start();
    if t.starts_with("<!doctype html") || t.starts_with("<html") {
        return Some("html");
    }
    if t.starts_with('<') && t.contains("<svg") {
        return Some("svg");
    }
    if t.starts_with("<?xml") {
        return Some("xml");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detector() -> FormatDetector {
        FormatDetector::new(Arc::new(FormatRegistry::with_builtin()))
    }

    fn id(d: &FormatDetector, bytes: &[u8], ext: Option<&str>) -> String {
        d.detect_bytes(bytes, ext).unwrap().format.to_string()
    }

    #[test]
    fn detects_common_signatures() {
        let d = detector();
        assert_eq!(id(&d, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", None), "png");
        assert_eq!(id(&d, &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10], None), "jpeg");
        assert_eq!(id(&d, b"%PDF-1.7\n", None), "pdf");
        assert_eq!(id(&d, b"RIFF\x24\0\0\0WAVEfmt ", None), "wav");
        assert_eq!(id(&d, b"RIFF\x24\0\0\0WEBPVP8 ", None), "webp");
        assert_eq!(id(&d, b"\0\0\0\x18ftypmp42\0\0\0\0", None), "mp4");
        assert_eq!(id(&d, b"\0\0\0\x18ftypM4A \0\0\0\0", None), "m4a");
        assert_eq!(id(&d, b"ID3\x04\0\0\0\0\0\0", None), "mp3");
    }

    #[test]
    fn content_wins_over_wrong_extension() {
        let d = detector();
        let r = d.detect_bytes(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", Some("jpg")).unwrap();
        assert_eq!(r.format.as_str(), "png");
        assert_eq!(r.confidence, Confidence::High);
    }

    #[test]
    fn looks_inside_zip_containers() {
        let d = detector();
        let mut docx = b"PK\x03\x04\x14\0\0\0\0\0".to_vec();
        docx.extend_from_slice(b"[Content_Types].xml....word/document.xml");
        assert_eq!(id(&d, &docx, None), "docx");

        let mut odt = b"PK\x03\x04\x14\0\0\0\0\0".to_vec();
        odt.extend_from_slice(b"mimetypeapplication/vnd.oasis.opendocument.text");
        assert_eq!(id(&d, &odt, None), "odt");

        assert_eq!(id(&d, b"PK\x03\x04\x14\0\0\0\0\0plain.txt", None), "zip");
    }

    #[test]
    fn detects_legacy_office_files() {
        let d = detector();
        let mut doc = OLE_MAGIC.to_vec();
        doc.extend_from_slice(&[0u8; 32]);
        doc.extend_from_slice(&utf16le("WordDocument"));
        assert_eq!(id(&d, &doc, None), "doc");

        let mut xls = OLE_MAGIC.to_vec();
        xls.extend_from_slice(&utf16le("Workbook"));
        assert_eq!(id(&d, &xls, Some("dat")), "xls");

        // no stream names in the first bytes: the extension decides
        let mut bare = OLE_MAGIC.to_vec();
        bare.extend_from_slice(&[0u8; 64]);
        assert_eq!(id(&d, &bare, Some("ppt")), "ppt");
    }

    #[test]
    fn text_heuristics() {
        let d = detector();
        assert_eq!(id(&d, b"<!DOCTYPE html><html></html>", None), "html");
        assert_eq!(id(&d, b"<?xml version=\"1.0\"?><svg xmlns=\"x\"/>", None), "svg");
        assert_eq!(id(&d, b"# Title\n\ntext", Some("md")), "md");
        assert_eq!(id(&d, b"hello world", None), "txt");
        assert_eq!(id(&d, b"a,b,c\n1,2,3\n", Some("csv")), "csv");
    }

    #[test]
    fn falls_back_to_extension_for_unknown_binary() {
        let d = detector();
        let r = d.detect_bytes(&[0, 1, 2, 3, 4, 5], Some("mkv")).unwrap();
        assert_eq!(r.format.as_str(), "mkv");
        assert_eq!(r.method, DetectionMethod::Extension);
        assert!(d.detect_bytes(&[0, 1, 2, 3], None).is_none());
        assert!(d.detect_bytes(&[], None).is_none());
    }

    #[test]
    fn detects_from_file() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("pic.bin");
        std::fs::write(&p, b"GIF89a\x01\0\x01\0").unwrap();
        assert_eq!(detector().detect_path(&p).unwrap().format.as_str(), "gif");
    }
}
