//! Engines implemented directly in Rust.

mod image_engine;
mod jpeg_pdf;
mod office_text;
mod text;
mod xml_text;

pub use image_engine::ImageEngine;
pub use jpeg_pdf::JpegPdfEngine;
pub use office_text::OfficeTextEngine;
pub use text::TextEngine;

use std::sync::Arc;

use crate::engine::EngineRegistry;
use crate::error::Result;

/// Registers every built-in engine. External engines (FFmpeg, ImageMagick, ...)
/// are added by the application on top of this.
pub fn register_builtin(registry: &mut EngineRegistry) -> Result<()> {
    registry.register(Arc::new(TextEngine))?;
    registry.register(Arc::new(JpegPdfEngine))?;
    registry.register(Arc::new(ImageEngine))?;
    registry.register(Arc::new(OfficeTextEngine))?;
    Ok(())
}
