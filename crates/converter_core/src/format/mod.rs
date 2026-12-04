//! Format model, [`FormatRegistry`] and [`FormatDetector`].

mod detector;
mod registry;

pub use detector::{Confidence, DetectionMethod, DetectionResult, FormatDetector};
pub use registry::FormatRegistry;

use std::fmt;

use serde::{Deserialize, Serialize};

/// Canonical, lowercase format identifier (`"jpeg"`, `"docx"`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FormatId(String);

impl FormatId {
    pub fn new(id: impl AsRef<str>) -> Self {
        Self(
            id.as_ref()
                .trim()
                .trim_start_matches('.')
                .to_ascii_lowercase(),
        )
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FormatId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for FormatId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for FormatId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum FormatCategory {
    Image,
    Audio,
    Video,
    Document,
    Text,
    Archive,
    Other,
}

impl FormatCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Document => "document",
            Self::Text => "text",
            Self::Archive => "archive",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormatInfo {
    pub id: FormatId,
    pub name: String,
    pub category: FormatCategory,
    /// Lowercase, without dot. The first one is canonical.
    pub extensions: Vec<String>,
    pub mime_types: Vec<String>,
}

impl FormatInfo {
    pub fn new(
        id: &str,
        name: &str,
        category: FormatCategory,
        extensions: &[&str],
        mime_types: &[&str],
    ) -> Self {
        Self {
            id: FormatId::new(id),
            name: name.to_string(),
            category,
            extensions: extensions.iter().map(|e| e.to_ascii_lowercase()).collect(),
            mime_types: mime_types.iter().map(|m| m.to_ascii_lowercase()).collect(),
        }
    }

    pub fn canonical_extension(&self) -> &str {
        self.extensions.first().map(String::as_str).unwrap_or(self.id.as_str())
    }
}
