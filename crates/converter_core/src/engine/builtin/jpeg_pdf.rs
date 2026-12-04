//! Built-in `jpeg -> pdf`: embeds the JPEG stream unchanged (lossless, no re-encoding)
//! into a one-page PDF. Other image formats reach PDF through the planner
//! (e.g. `png -> jpeg -> pdf`).
//!
//! Options: `dpi` (default 150): decides the physical page size.

use std::fs;

use crate::engine::tools::int_option;
use crate::engine::{
    Capability, ConversionEngine, EngineContext, EngineDescriptor, EngineJob, EngineKind, EngineOutput,
};
use crate::error::{ConvError, Result};

const ID: &str = "builtin.jpeg2pdf";

pub struct JpegPdfEngine;

fn fail(message: impl Into<String>) -> ConvError {
    ConvError::EngineFailed {
        engine: ID.into(),
        message: message.into(),
    }
}

/// `(width, height, components)` from the first baseline/extended/progressive SOF marker.
pub(crate) fn jpeg_info(b: &[u8]) -> Option<(u32, u32, u8)> {
    if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 {
        return None;
    }
    let mut i = 2;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = b[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        if m == 0x01 || (0xD0..=0xD8).contains(&m) {
            i += 2;
            continue;
        }
        if m == 0xD9 || m == 0xDA {
            return None; // end / scan before any frame header
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        if matches!(m, 0xC0 | 0xC1 | 0xC2) {
            if i + 10 > b.len() {
                return None;
            }
            let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
            let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
            return Some((w, h, b[i + 9]));
        }
        i += 2 + len;
    }
    None
}

/// Builds a single-page PDF around the JPEG data.
pub(crate) fn build_pdf(jpeg: &[u8], dpi: f64) -> Result<Vec<u8>> {
    let (w, h, comps) = jpeg_info(jpeg).ok_or_else(|| fail("not a supported JPEG (baseline/progressive)"))?;
    if w == 0 || h == 0 {
        return Err(fail("JPEG has zero size"));
    }
    let (color_space, decode) = match comps {
        1 => ("/DeviceGray", ""),
        3 => ("/DeviceRGB", ""),
        4 => ("/DeviceCMYK", " /Decode [1 0 1 0 1 0 1 0]"), // Adobe CMYK JPEGs are stored inverted
        n => return Err(fail(format!("unsupported JPEG component count {n}"))),
    };
    let w_pt = w as f64 * 72.0 / dpi;
    let h_pt = h as f64 * 72.0 / dpi;
    let content = format!("q {w_pt:.2} 0 0 {h_pt:.2} 0 0 cm /Im0 Do Q");

    let mut out: Vec<u8> = Vec::with_capacity(jpeg.len() + 1024);
    let mut offsets: Vec<usize> = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut obj = |out: &mut Vec<u8>, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offsets.len()).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };

    obj(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
    obj(&mut out, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    obj(
        &mut out,
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w_pt:.2} {h_pt:.2}] \
             /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>"
        )
        .as_bytes(),
    );
    let mut image = format!(
        "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace {color_space} \
         /BitsPerComponent 8 /Filter /DCTDecode{decode} /Length {} >>\nstream\n",
        jpeg.len()
    )
    .into_bytes();
    image.extend_from_slice(jpeg);
    image.extend_from_slice(b"\nendstream");
    obj(&mut out, &image);
    obj(
        &mut out,
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).as_bytes(),
    );

    let xref_pos = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for off in &offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
            offsets.len() + 1
        )
        .as_bytes(),
    );
    Ok(out)
}

impl ConversionEngine for JpegPdfEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: ID.into(),
            name: "Built-in JPEG to PDF".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
            kind: EngineKind::Builtin,
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        vec![Capability::new("jpeg", "pdf", 5)]
    }

    fn convert(&self, job: &EngineJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        let dpi = int_option(ID, &job.options, "dpi", 150, 24, 2400)? as f64;
        let jpeg = fs::read(&job.input)?;
        let pdf = build_pdf(&jpeg, dpi)?;
        fs::write(&job.output, &pdf)?;
        ctx.progress.report(1.0, None);
        Ok(EngineOutput {
            output: job.output.clone(),
            bytes_written: pdf.len() as u64,
            warnings: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal byte sequence with a valid SOI + SOF0 header (enough for the parser).
    fn fake_jpeg(w: u16, h: u16, comps: u8) -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        b.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&w.to_be_bytes());
        b.push(comps);
        b.extend_from_slice(&[0u8; 9]);
        b.extend_from_slice(&[0xFF, 0xD9]);
        b
    }

    #[test]
    fn reads_dimensions() {
        assert_eq!(jpeg_info(&fake_jpeg(640, 480, 3)), Some((640, 480, 3)));
        assert_eq!(jpeg_info(b"not a jpeg"), None);
    }

    #[test]
    fn xref_offsets_are_correct() {
        let pdf = build_pdf(&fake_jpeg(8, 4, 3), 72.0).unwrap();
        let text = String::from_utf8_lossy(&pdf).into_owned();
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains("/Width 8 /Height 4"));
        assert!(text.contains("/MediaBox [0 0 8.00 4.00]"));
        assert!(text.trim_end().ends_with("%%EOF"));

        let start: usize = text
            .rsplit("startxref\n")
            .next()
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(&pdf[start..start + 4], b"xref");
        // every object offset points at "<n> 0 obj"
        let tail = String::from_utf8_lossy(&pdf[start..]).into_owned();
        let entries: Vec<usize> = tail
            .lines()
            .skip(3) // "xref", "0 6", free entry
            .take(5)
            .map(|l| l[..10].parse().unwrap())
            .collect();
        for (i, off) in entries.iter().enumerate() {
            let expect = format!("{} 0 obj", i + 1);
            assert_eq!(&pdf[*off..*off + expect.len()], expect.as_bytes());
        }
    }

    #[test]
    fn cmyk_gets_inverted_decode_and_odd_inputs_fail() {
        let pdf = build_pdf(&fake_jpeg(2, 2, 4), 150.0).unwrap();
        assert!(String::from_utf8_lossy(&pdf).contains("/Decode [1 0 1 0 1 0 1 0]"));
        assert!(build_pdf(&fake_jpeg(2, 2, 2), 150.0).is_err());
        assert!(build_pdf(b"garbage", 150.0).is_err());
    }
}
