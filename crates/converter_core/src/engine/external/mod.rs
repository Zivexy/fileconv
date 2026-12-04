//! Engines wrapping external command-line tools. They are discovered at runtime
//! through [`ToolLocator`](super::tools::ToolLocator) and report themselves as
//! unavailable (with an install hint) when the tool is missing.

mod archive;
mod ffmpeg;
mod libreoffice;
mod pandoc;
mod pdf;
mod pdfium;
mod vips;

pub use archive::ArchiveEngine;
pub use ffmpeg::FfmpegEngine;
pub use libreoffice::LibreOfficeEngine;
pub use pandoc::PandocEngine;
pub use pdf::PdfEngine;
pub use pdfium::PdfiumEngine;
pub use vips::VipsEngine;

use std::sync::Arc;

use super::tools::ToolLocator;
use super::EngineRegistry;
use crate::error::Result;
use crate::platform::PlatformAdapter;

/// Registers PDFium, FFmpeg, libvips, 7-Zip, PDF tools, LibreOffice and Pandoc.
pub fn register_external(registry: &mut EngineRegistry, platform: Arc<dyn PlatformAdapter>) -> Result<()> {
    registry.register(Arc::new(PdfiumEngine::new(platform.clone())))?;
    let tools = ToolLocator::new(platform);
    registry.register(Arc::new(FfmpegEngine::new(tools.clone())))?;
    registry.register(Arc::new(VipsEngine::new(tools.clone())))?;
    registry.register(Arc::new(ArchiveEngine::new(tools.clone())))?;
    registry.register(Arc::new(PdfEngine::new(tools.clone())))?;
    registry.register(Arc::new(LibreOfficeEngine::new(tools.clone())))?;
    registry.register(Arc::new(PandocEngine::new(tools)))?;
    Ok(())
}
