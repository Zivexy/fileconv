//! PDFium engine: renders and reads PDFs through the PDFium shared library, loaded
//! at runtime (`libloading`). No external process is needed, so it also works on
//! Android, where Poppler / Ghostscript cannot be started.
//!
//! The library is **not** bundled. Put a build from
//! <https://github.com/bblanchon/pdfium-binaries> next to the application:
//! `libpdfium.so` (Linux, Android), `pdfium.dll` (Windows) or `libpdfium.dylib`
//! (macOS), either in the `engines/` folder, in the app data dir, or anywhere the
//! system loader finds it. `PDFIUM_LIB` may point at the file explicitly.
//! On Android ship it as `jniLibs/<abi>/libpdfium.so`.
//!
//! Conversions: `pdf -> png` (options `page`, `dpi`, `max_size`), `pdf -> txt`
//! (all pages, or `page`), previews. PDFium is not thread-safe: all calls are
//! serialised by one global lock.

use std::ffi::{c_char, c_int, c_ulong, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use libloading::Library;

use crate::engine::tools::{ensure_output, int_option};
use crate::engine::{
    Capability, ConversionEngine, EngineAvailability, EngineContext, EngineDescriptor, EngineJob, EngineKind,
    EngineOutput, ThumbnailCapability, ThumbnailJob,
};
use crate::error::{ConvError, Result};
use crate::platform::{OsKind, PlatformAdapter};

const ID: &str = "pdfium";
/// Hard limits against decompression-bomb style PDFs.
const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 120_000_000;

static PDFIUM_LOCK: Mutex<()> = Mutex::new(());

type Doc = *mut c_void;
type Page = *mut c_void;
type Bitmap = *mut c_void;
type TextPage = *mut c_void;

/// Function pointers resolved from the shared library.
struct Api {
    init_library: unsafe extern "C" fn(),
    load_mem_document: unsafe extern "C" fn(*const c_void, c_int, *const c_char) -> Doc,
    last_error: unsafe extern "C" fn() -> c_ulong,
    page_count: unsafe extern "C" fn(Doc) -> c_int,
    load_page: unsafe extern "C" fn(Doc, c_int) -> Page,
    close_page: unsafe extern "C" fn(Page),
    close_document: unsafe extern "C" fn(Doc),
    page_width: unsafe extern "C" fn(Page) -> f32,
    page_height: unsafe extern "C" fn(Page) -> f32,
    bitmap_create: unsafe extern "C" fn(c_int, c_int, c_int) -> Bitmap,
    bitmap_fill_rect: unsafe extern "C" fn(Bitmap, c_int, c_int, c_int, c_int, c_ulong),
    bitmap_buffer: unsafe extern "C" fn(Bitmap) -> *mut c_void,
    bitmap_stride: unsafe extern "C" fn(Bitmap) -> c_int,
    bitmap_destroy: unsafe extern "C" fn(Bitmap),
    render_page: unsafe extern "C" fn(Bitmap, Page, c_int, c_int, c_int, c_int, c_int, c_int),
    text_load_page: unsafe extern "C" fn(Page) -> TextPage,
    text_count_chars: unsafe extern "C" fn(TextPage) -> c_int,
    text_get_text: unsafe extern "C" fn(TextPage, c_int, c_int, *mut u16) -> c_int,
    text_close_page: unsafe extern "C" fn(TextPage),
    // keep the library loaded for as long as the pointers are used
    _lib: Library,
}

// The raw function pointers are plain addresses; every call goes through PDFIUM_LOCK.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

fn fail(message: impl Into<String>) -> ConvError {
    ConvError::EngineFailed {
        engine: ID.into(),
        message: message.into(),
    }
}

/// Resolves one exported function (a plain, `Copy` function pointer).
fn sym<T: Copy>(lib: &Library, name: &str) -> std::result::Result<T, String> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    // SAFETY: the declared signature `T` matches PDFium's public C API (fpdfview.h, fpdf_text.h).
    let symbol: libloading::Symbol<T> =
        unsafe { lib.get(&bytes) }.map_err(|e| format!("missing symbol {name}: {e}"))?;
    Ok(*symbol)
}

impl Api {
    fn load(path: &Path) -> std::result::Result<Api, String> {
        // SAFETY: loading a shared library runs its initialisers; the user installed it on purpose.
        let lib = unsafe { Library::new(path) }.map_err(|e| format!("{}: {e}", path.display()))?;
        let api = Api {
            init_library: sym(&lib, "FPDF_InitLibrary")?,
            load_mem_document: sym(&lib, "FPDF_LoadMemDocument")?,
            last_error: sym(&lib, "FPDF_GetLastError")?,
            page_count: sym(&lib, "FPDF_GetPageCount")?,
            load_page: sym(&lib, "FPDF_LoadPage")?,
            close_page: sym(&lib, "FPDF_ClosePage")?,
            close_document: sym(&lib, "FPDF_CloseDocument")?,
            page_width: sym(&lib, "FPDF_GetPageWidthF")?,
            page_height: sym(&lib, "FPDF_GetPageHeightF")?,
            bitmap_create: sym(&lib, "FPDFBitmap_Create")?,
            bitmap_fill_rect: sym(&lib, "FPDFBitmap_FillRect")?,
            bitmap_buffer: sym(&lib, "FPDFBitmap_GetBuffer")?,
            bitmap_stride: sym(&lib, "FPDFBitmap_GetStride")?,
            bitmap_destroy: sym(&lib, "FPDFBitmap_Destroy")?,
            render_page: sym(&lib, "FPDF_RenderPageBitmap")?,
            text_load_page: sym(&lib, "FPDFText_LoadPage")?,
            text_count_chars: sym(&lib, "FPDFText_CountChars")?,
            text_get_text: sym(&lib, "FPDFText_GetText")?,
            text_close_page: sym(&lib, "FPDFText_ClosePage")?,
            _lib: lib,
        };
        // SAFETY: first call into the freshly loaded library.
        unsafe { (api.init_library)() };
        Ok(api)
    }
}

/// An open document (bytes must outlive the document handle).
struct Document<'a> {
    api: &'a Api,
    handle: Doc,
    _data: Vec<u8>,
}

impl Drop for Document<'_> {
    fn drop(&mut self) {
        // SAFETY: handle came from FPDF_LoadMemDocument and is closed exactly once.
        unsafe { (self.api.close_document)(self.handle) };
    }
}

impl<'a> Document<'a> {
    fn open(api: &'a Api, path: &Path) -> Result<Self> {
        let data = fs::read(path)?;
        let len = c_int::try_from(data.len()).map_err(|_| fail("PDF is larger than 2 GiB"))?;
        // SAFETY: `data` stays alive inside the struct for the lifetime of the handle.
        let handle = unsafe { (api.load_mem_document)(data.as_ptr().cast(), len, std::ptr::null()) };
        if handle.is_null() {
            // SAFETY: plain getter.
            let code = unsafe { (api.last_error)() };
            return Err(fail(match code {
                4 => "the PDF is password protected".to_string(),
                3 => "the file is not a valid PDF".to_string(),
                c => format!("PDFium could not open the file (error {c})"),
            }));
        }
        Ok(Self { api, handle, _data: data })
    }

    fn pages(&self) -> i32 {
        // SAFETY: valid handle.
        unsafe { (self.api.page_count)(self.handle) }
    }

    fn page(&self, index: i32) -> Result<PageGuard<'_>> {
        // SAFETY: valid handle and index checked by the caller.
        let handle = unsafe { (self.api.load_page)(self.handle, index) };
        if handle.is_null() {
            return Err(fail(format!("cannot load page {}", index + 1)));
        }
        Ok(PageGuard { api: self.api, handle })
    }
}

struct PageGuard<'a> {
    api: &'a Api,
    handle: Page,
}

impl Drop for PageGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: closed exactly once.
        unsafe { (self.api.close_page)(self.handle) };
    }
}

/// `(width_px, height_px)` for a page of `w_pt x h_pt` points.
pub(crate) fn target_size(w_pt: f32, h_pt: f32, dpi: f32, max_size: Option<u32>) -> Result<(u32, u32)> {
    if !(w_pt > 0.0 && h_pt > 0.0) {
        return Err(fail("the page has no size"));
    }
    let scale = match max_size {
        Some(m) => m as f32 / w_pt.max(h_pt),
        None => dpi / 72.0,
    };
    let w = (w_pt * scale).round().max(1.0);
    let h = (h_pt * scale).round().max(1.0);
    if w > MAX_SIDE as f32 || h > MAX_SIDE as f32 || (w as u64) * (h as u64) > MAX_PIXELS {
        return Err(fail(format!("rendering {w}x{h} px is too large; lower dpi or set max_size")));
    }
    Ok((w as u32, h as u32))
}

/// BGRA (PDFium, possibly with row padding) -> tightly packed RGBA.
pub(crate) fn bgra_to_rgba(src: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let row = &src[y * stride..y * stride + width * 4];
        for px in row.chunks_exact(4) {
            out.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    out
}

/// UTF-16 buffer from `FPDFText_GetText` (NUL terminated) -> text with `\n` line ends.
pub(crate) fn utf16_to_text(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).replace("\r\n", "\n").replace('\r', "\n")
}

pub struct PdfiumEngine {
    platform: Arc<dyn PlatformAdapter>,
    api: Mutex<Option<Arc<Api>>>,
    last_error: Mutex<Option<String>>,
}

impl PdfiumEngine {
    pub fn new(platform: Arc<dyn PlatformAdapter>) -> Self {
        Self {
            platform,
            api: Mutex::new(None),
            last_error: Mutex::new(None),
        }
    }

    fn library_names(&self) -> &'static [&'static str] {
        match self.platform.info().os {
            OsKind::Windows => &["pdfium.dll"],
            OsKind::MacOs => &["libpdfium.dylib"],
            _ => &["libpdfium.so"],
        }
    }

    /// Candidate paths in priority order; bare names are resolved by the system loader.
    fn candidates(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(p) = std::env::var_os("PDFIUM_LIB") {
            out.push(PathBuf::from(p));
        }
        let paths = self.platform.paths();
        let mut dirs: Vec<PathBuf> = paths.bin_dirs.clone();
        dirs.push(paths.app_data_dir.join("libs"));
        for dir in dirs {
            for name in self.library_names() {
                out.push(dir.join(name));
            }
        }
        for name in self.library_names() {
            out.push(PathBuf::from(name));
        }
        out
    }

    fn api(&self) -> Result<Arc<Api>> {
        let mut guard = self.api.lock().map_err(|_| fail("internal lock poisoned"))?;
        if let Some(api) = guard.as_ref() {
            return Ok(api.clone());
        }
        // negative cache: do not retry dlopen on every planner call (see `refresh`)
        if let Some(message) = self.last_error.lock().ok().and_then(|g| g.clone()) {
            return Err(fail(message));
        }
        let mut errors = Vec::new();
        for path in self.candidates() {
            // absolute candidates must exist; bare names go to the system loader
            if path.is_absolute() && !path.is_file() {
                continue;
            }
            match Api::load(&path) {
                Ok(api) => {
                    let api = Arc::new(api);
                    *guard = Some(api.clone());
                    return Ok(api);
                }
                Err(e) => errors.push(e),
            }
        }
        let message = format!(
            "PDFium library not found (looked for {}); {}",
            self.library_names().join(", "),
            errors.last().cloned().unwrap_or_default()
        );
        if let Ok(mut le) = self.last_error.lock() {
            *le = Some(message.clone());
        }
        Err(fail(message))
    }

    fn lock() -> MutexGuard<'static, ()> {
        PDFIUM_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Renders one page into a PNG file.
    fn render_png(&self, input: &Path, output: &Path, page_no: i32, dpi: f32, max_size: Option<u32>) -> Result<()> {
        let api = self.api()?;
        let _guard = Self::lock();
        let doc = Document::open(&api, input)?;
        let count = doc.pages();
        if page_no < 1 || page_no > count {
            return Err(fail(format!("page {page_no} does not exist (the document has {count})")));
        }
        let page = doc.page(page_no - 1)?;
        // SAFETY: valid page handle.
        let (w_pt, h_pt) = unsafe { ((api.page_width)(page.handle), (api.page_height)(page.handle)) };
        let (w, h) = target_size(w_pt, h_pt, dpi, max_size)?;

        // SAFETY: bitmap functions are used per the PDFium docs; the bitmap is destroyed below.
        let rgba = unsafe {
            let bitmap = (api.bitmap_create)(w as c_int, h as c_int, 0);
            if bitmap.is_null() {
                return Err(fail("could not allocate the page bitmap"));
            }
            (api.bitmap_fill_rect)(bitmap, 0, 0, w as c_int, h as c_int, 0xFFFF_FFFF);
            // flags: 0x01 = FPDF_ANNOT (draw annotations)
            (api.render_page)(bitmap, page.handle, 0, 0, w as c_int, h as c_int, 0, 0x01);
            let buffer = (api.bitmap_buffer)(bitmap) as *const u8;
            let stride = (api.bitmap_stride)(bitmap) as usize;
            let rgba = if buffer.is_null() || stride < (w as usize) * 4 {
                None
            } else {
                let src = std::slice::from_raw_parts(buffer, stride * h as usize);
                Some(bgra_to_rgba(src, w as usize, h as usize, stride))
            };
            (api.bitmap_destroy)(bitmap);
            rgba
        };
        let rgba = rgba.ok_or_else(|| fail("PDFium returned an invalid bitmap"))?;
        let img = image::RgbaImage::from_raw(w, h, rgba).ok_or_else(|| fail("bitmap size mismatch"))?;
        img.save_with_format(output, image::ImageFormat::Png)
            .map_err(|e| fail(format!("cannot write PNG: {e}")))?;
        Ok(())
    }

    /// Text of one page (`Some`) or of the whole document (`None`).
    fn extract_text(&self, input: &Path, page_no: Option<i32>, ctx: &EngineContext<'_>) -> Result<String> {
        let api = self.api()?;
        let _guard = Self::lock();
        let doc = Document::open(&api, input)?;
        let count = doc.pages();
        let range = match page_no {
            Some(p) if p >= 1 && p <= count => (p - 1)..p,
            Some(p) => return Err(fail(format!("page {p} does not exist (the document has {count})"))),
            None => 0..count,
        };
        let mut text = String::new();
        for index in range {
            ctx.cancel.check()?;
            let page = doc.page(index)?;
            // SAFETY: valid page handle; the buffer holds `n + 1` UTF-16 units as the API requires.
            unsafe {
                let tp = (api.text_load_page)(page.handle);
                if tp.is_null() {
                    continue;
                }
                let n = (api.text_count_chars)(tp);
                if n > 0 {
                    let mut buf = vec![0u16; n as usize + 1];
                    let written = (api.text_get_text)(tp, 0, n, buf.as_mut_ptr());
                    if written > 0 {
                        text.push_str(&utf16_to_text(&buf));
                    }
                }
                (api.text_close_page)(tp);
            }
            if index + 1 < count {
                text.push_str("\n\n");
            }
            ctx.progress.report((index + 1) as f32 / count.max(1) as f32, None);
        }
        Ok(text)
    }
}

impl ConversionEngine for PdfiumEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: ID.into(),
            name: "PDFium".into(),
            version: None,
            kind: EngineKind::Native,
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        if self.api().is_err() {
            return Vec::new();
        }
        vec![Capability::new("pdf", "png", 15), Capability::new("pdf", "txt", 12).lossy()]
    }

    fn thumbnail_formats(&self) -> Vec<ThumbnailCapability> {
        if self.api().is_err() {
            return Vec::new();
        }
        vec![ThumbnailCapability::new("pdf", 12)]
    }

    fn refresh(&self) {
        if let Ok(mut e) = self.last_error.lock() {
            *e = None;
        }
    }

    fn availability(&self, _platform: &dyn PlatformAdapter) -> EngineAvailability {
        match self.api() {
            Ok(_) => EngineAvailability::Available,
            Err(e) => EngineAvailability::Unavailable(match e {
                ConvError::EngineFailed { message, .. } => message,
                other => other.to_string(),
            }),
        }
    }

    fn convert(&self, job: &EngineJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        let o = &job.options;
        match job.to.as_str() {
            "png" => {
                let page = int_option(ID, o, "page", 1, 1, 100_000)? as i32;
                let dpi = int_option(ID, o, "dpi", 150, 36, 600)? as f32;
                let max_size = if o.contains_key("max_size") {
                    Some(int_option(ID, o, "max_size", 0, 16, MAX_SIDE as i64)? as u32)
                } else {
                    None
                };
                ctx.progress.report(0.1, Some("rendering"));
                self.render_png(&job.input, &job.output, page, dpi, max_size)?;
            }
            "txt" => {
                let page = if o.contains_key("page") {
                    Some(int_option(ID, o, "page", 1, 1, 100_000)? as i32)
                } else {
                    None
                };
                let text = self.extract_text(&job.input, page, ctx)?;
                fs::write(&job.output, text.as_bytes())?;
            }
            other => return Err(fail(format!("unsupported conversion pdf -> {other}"))),
        }
        let bytes = ensure_output(ID, &job.output).or_else(|e| {
            // an empty text layer is a valid (if useless) result
            if job.to.as_str() == "txt" && job.output.is_file() { Ok(0) } else { Err(e) }
        })?;
        ctx.progress.report(1.0, None);
        Ok(EngineOutput {
            output: job.output.clone(),
            bytes_written: bytes,
            warnings: Vec::new(),
        })
    }

    fn thumbnail(&self, job: &ThumbnailJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        self.render_png(&job.input, &job.output, 1, 72.0, Some(job.max_size))?;
        let bytes = ensure_output(ID, &job.output)?;
        Ok(EngineOutput { output: job.output.clone(), bytes_written: bytes, warnings: Vec::new() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_from_dpi_and_max_size() {
        // A4 at 72 dpi is 595 x 842 points
        assert_eq!(target_size(595.0, 842.0, 72.0, None).unwrap(), (595, 842));
        assert_eq!(target_size(595.0, 842.0, 144.0, None).unwrap(), (1190, 1684));
        assert_eq!(target_size(600.0, 300.0, 150.0, Some(200)).unwrap(), (200, 100));
        assert!(target_size(0.0, 100.0, 72.0, None).is_err());
        assert!(target_size(20_000.0, 20_000.0, 600.0, None).is_err());
    }

    #[test]
    fn converts_pixel_layout() {
        // 2 pixels per row, stride padded to 12 bytes; BGRA -> RGBA with opaque alpha
        let src = [1, 2, 3, 0, 4, 5, 6, 0, 9, 9, 9, 9, 7, 8, 9, 0, 10, 11, 12, 0, 9, 9, 9, 9];
        assert_eq!(
            bgra_to_rgba(&src, 2, 2, 12),
            vec![3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 12, 11, 10, 255]
        );
    }

    #[test]
    fn decodes_text_buffers() {
        let buf: Vec<u16> = "ab\r\ncd\0xx".encode_utf16().collect();
        assert_eq!(utf16_to_text(&buf), "ab\ncd");
    }
}
