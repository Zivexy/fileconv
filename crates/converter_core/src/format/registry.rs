use std::collections::{BTreeMap, HashMap};

use super::{FormatCategory, FormatId, FormatInfo};
use crate::error::{ConvError, Result};

/// Catalogue of known formats with lookup by id, extension and MIME type.
#[derive(Debug, Default, Clone)]
pub struct FormatRegistry {
    formats: BTreeMap<FormatId, FormatInfo>,
    by_ext: HashMap<String, FormatId>,
    by_mime: HashMap<String, FormatId>,
}

impl FormatRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registry pre-filled with [`builtin_formats`].
    pub fn with_builtin() -> Self {
        let mut r = Self::new();
        for f in builtin_formats() {
            r.register(f);
        }
        r
    }

    /// Adds (or replaces) a format and indexes its extensions / MIME types.
    pub fn register(&mut self, info: FormatInfo) {
        for ext in &info.extensions {
            self.by_ext.insert(ext.clone(), info.id.clone());
        }
        for mime in &info.mime_types {
            self.by_mime.insert(mime.clone(), info.id.clone());
        }
        self.formats.insert(info.id.clone(), info);
    }

    pub fn get(&self, id: &FormatId) -> Option<&FormatInfo> {
        self.formats.get(id)
    }

    pub fn contains(&self, id: &FormatId) -> bool {
        self.formats.contains_key(id)
    }

    pub fn by_extension(&self, ext: &str) -> Option<&FormatInfo> {
        let key = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        self.by_ext.get(&key).and_then(|id| self.formats.get(id))
    }

    pub fn by_mime(&self, mime: &str) -> Option<&FormatInfo> {
        let key = mime.trim().to_ascii_lowercase();
        self.by_mime.get(&key).and_then(|id| self.formats.get(id))
    }

    pub fn list(&self) -> impl Iterator<Item = &FormatInfo> {
        self.formats.values()
    }

    pub fn by_category(&self, category: FormatCategory) -> impl Iterator<Item = &FormatInfo> {
        self.formats.values().filter(move |f| f.category == category)
    }

    pub fn canonical_extension(&self, id: &FormatId) -> Option<&str> {
        self.get(id).map(FormatInfo::canonical_extension)
    }

    /// Resolves a user-supplied string (id, extension or MIME type) to a known format.
    pub fn resolve(&self, text: &str) -> Result<FormatId> {
        let id = FormatId::new(text);
        if self.contains(&id) {
            return Ok(id);
        }
        if let Some(f) = self.by_extension(text) {
            return Ok(f.id.clone());
        }
        if let Some(f) = self.by_mime(text) {
            return Ok(f.id.clone());
        }
        Err(ConvError::UnknownFormat(text.to_string()))
    }
}

/// Formats known out of the box. Extend by calling [`FormatRegistry::register`].
pub fn builtin_formats() -> Vec<FormatInfo> {
    use FormatCategory::*;
    vec![
        // images
        FormatInfo::new("png", "PNG image", Image, &["png"], &["image/png"]),
        FormatInfo::new("jpeg", "JPEG image", Image, &["jpg", "jpeg", "jpe"], &["image/jpeg"]),
        FormatInfo::new("gif", "GIF image", Image, &["gif"], &["image/gif"]),
        FormatInfo::new("bmp", "BMP image", Image, &["bmp"], &["image/bmp"]),
        FormatInfo::new("tiff", "TIFF image", Image, &["tiff", "tif"], &["image/tiff"]),
        FormatInfo::new("webp", "WebP image", Image, &["webp"], &["image/webp"]),
        FormatInfo::new("heic", "HEIC image", Image, &["heic", "heif"], &["image/heic", "image/heif"]),
        FormatInfo::new("avif", "AVIF image", Image, &["avif"], &["image/avif"]),
        FormatInfo::new("svg", "SVG image", Image, &["svg"], &["image/svg+xml"]),
        // audio
        FormatInfo::new("mp3", "MP3 audio", Audio, &["mp3"], &["audio/mpeg"]),
        FormatInfo::new("wav", "WAV audio", Audio, &["wav"], &["audio/wav", "audio/x-wav"]),
        FormatInfo::new("flac", "FLAC audio", Audio, &["flac"], &["audio/flac"]),
        FormatInfo::new("ogg", "Ogg audio", Audio, &["ogg", "oga", "opus"], &["audio/ogg"]),
        FormatInfo::new("m4a", "M4A audio", Audio, &["m4a"], &["audio/mp4", "audio/x-m4a"]),
        FormatInfo::new("aac", "AAC audio", Audio, &["aac"], &["audio/aac"]),
        // video
        FormatInfo::new("mp4", "MP4 video", Video, &["mp4", "m4v"], &["video/mp4"]),
        FormatInfo::new("mkv", "Matroska video", Video, &["mkv"], &["video/x-matroska"]),
        FormatInfo::new("webm", "WebM video", Video, &["webm"], &["video/webm"]),
        FormatInfo::new("avi", "AVI video", Video, &["avi"], &["video/x-msvideo"]),
        FormatInfo::new("mov", "QuickTime video", Video, &["mov"], &["video/quicktime"]),
        // documents
        FormatInfo::new("pdf", "PDF document", Document, &["pdf"], &["application/pdf"]),
        FormatInfo::new(
            "docx",
            "Word document",
            Document,
            &["docx"],
            &["application/vnd.openxmlformats-officedocument.wordprocessingml.document"],
        ),
        FormatInfo::new(
            "xlsx",
            "Excel workbook",
            Document,
            &["xlsx"],
            &["application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"],
        ),
        FormatInfo::new(
            "pptx",
            "PowerPoint presentation",
            Document,
            &["pptx"],
            &["application/vnd.openxmlformats-officedocument.presentationml.presentation"],
        ),
        FormatInfo::new("odt", "OpenDocument text", Document, &["odt"], &["application/vnd.oasis.opendocument.text"]),
        FormatInfo::new("ods", "OpenDocument spreadsheet", Document, &["ods"], &["application/vnd.oasis.opendocument.spreadsheet"]),
        FormatInfo::new("odp", "OpenDocument presentation", Document, &["odp"], &["application/vnd.oasis.opendocument.presentation"]),
        FormatInfo::new("doc", "Word 97-2003 document", Document, &["doc"], &["application/msword"]),
        FormatInfo::new("xls", "Excel 97-2003 workbook", Document, &["xls"], &["application/vnd.ms-excel"]),
        FormatInfo::new("ppt", "PowerPoint 97-2003 presentation", Document, &["ppt"], &["application/vnd.ms-powerpoint"]),
        FormatInfo::new("rtf", "Rich Text Format", Document, &["rtf"], &["application/rtf", "text/rtf"]),
        FormatInfo::new("epub", "EPUB e-book", Document, &["epub"], &["application/epub+zip"]),
        // text
        FormatInfo::new("txt", "Plain text", Text, &["txt", "text", "log"], &["text/plain"]),
        FormatInfo::new("md", "Markdown", Text, &["md", "markdown"], &["text/markdown"]),
        FormatInfo::new("html", "HTML", Text, &["html", "htm", "xhtml"], &["text/html"]),
        FormatInfo::new("tex", "LaTeX", Text, &["tex", "latex"], &["application/x-tex", "text/x-tex"]),
        FormatInfo::new("rst", "reStructuredText", Text, &["rst"], &["text/x-rst"]),
        FormatInfo::new("csv", "CSV", Text, &["csv"], &["text/csv"]),
        FormatInfo::new("json", "JSON", Text, &["json"], &["application/json"]),
        FormatInfo::new("xml", "XML", Text, &["xml"], &["application/xml", "text/xml"]),
        // archives
        FormatInfo::new("zip", "ZIP archive", Archive, &["zip"], &["application/zip"]),
        FormatInfo::new("7z", "7-Zip archive", Archive, &["7z"], &["application/x-7z-compressed"]),
        FormatInfo::new("tar", "TAR archive", Archive, &["tar"], &["application/x-tar"]),
        FormatInfo::new("gz", "Gzip archive", Archive, &["gz", "gzip"], &["application/gzip"]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_ids_extensions_and_mimes() {
        let r = FormatRegistry::with_builtin();
        assert_eq!(r.resolve("PNG").unwrap().as_str(), "png");
        assert_eq!(r.resolve(".JPG").unwrap().as_str(), "jpeg");
        assert_eq!(r.resolve("image/webp").unwrap().as_str(), "webp");
        assert!(matches!(r.resolve("nope"), Err(ConvError::UnknownFormat(_))));
    }

    #[test]
    fn canonical_extension_is_first() {
        let r = FormatRegistry::with_builtin();
        assert_eq!(r.canonical_extension(&"jpeg".into()), Some("jpg"));
    }

    #[test]
    fn extensions_are_unique_across_builtins() {
        let mut seen = std::collections::HashSet::new();
        for f in builtin_formats() {
            for e in f.extensions {
                assert!(seen.insert(e.clone()), "duplicate extension {e}");
            }
        }
    }
}
