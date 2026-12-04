//! Pure-Rust text extraction from office documents (works on every platform,
//! including Android where LibreOffice cannot run).
//!
//! * `docx`, `odt`, `pptx`, `odp`, `epub` -> `txt`
//! * `xlsx` -> `csv` (first worksheet; option `sheet` = 1-based number)
//!
//! Layout, images and formatting are dropped by design.

use std::fs::File;
use std::io::Read;

use zip::ZipArchive;

use super::xml_text::{attr, decode_entities, for_each_token, Tok};
use crate::engine::tools::int_option;
use crate::engine::{
    Capability, ConversionEngine, EngineContext, EngineDescriptor, EngineJob, EngineKind, EngineOutput,
};
use crate::error::{ConvError, Result};

const ID: &str = "builtin.office-text";
/// Guard against zip bombs: no single XML part may expand beyond this.
const MAX_PART: u64 = 256 * 1024 * 1024;

pub struct OfficeTextEngine;

fn fail(message: impl Into<String>) -> ConvError {
    ConvError::EngineFailed {
        engine: ID.into(),
        message: message.into(),
    }
}

// ---------------------------------------------------------------- extractors

/// `word/document.xml` -> text
pub(crate) fn docx_text(xml: &str) -> String {
    let mut out = String::new();
    let mut in_t = false;
    for_each_token(xml, |t| match t {
        Tok::Open { name: "w:t", .. } => in_t = true,
        Tok::Open { name: "w:tab", .. } => out.push('\t'),
        Tok::Open { name: "w:br", .. } | Tok::Open { name: "w:cr", .. } => out.push('\n'),
        Tok::Close("w:t") => in_t = false,
        Tok::Close("w:p") => out.push('\n'),
        Tok::Close("w:tc") => out.push('\t'),
        Tok::Text(s) if in_t => out.push_str(&decode_entities(s)),
        _ => {}
    });
    out
}

/// ODF `content.xml` (text and presentations) -> text
pub(crate) fn odf_text(xml: &str) -> String {
    let mut out = String::new();
    let mut para_depth = 0usize;
    for_each_token(xml, |t| match t {
        Tok::Open { name: "text:p", self_closing, .. } | Tok::Open { name: "text:h", self_closing, .. } => {
            if self_closing {
                out.push('\n');
            } else {
                para_depth += 1;
            }
        }
        Tok::Close("text:p") | Tok::Close("text:h") => {
            para_depth = para_depth.saturating_sub(1);
            out.push('\n');
        }
        Tok::Open { name: "text:tab", .. } => out.push('\t'),
        Tok::Open { name: "text:line-break", .. } => out.push('\n'),
        Tok::Open { name: "text:s", attrs, .. } => {
            let n = attr(attrs, "text:c").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1);
            out.extend(std::iter::repeat(' ').take(n.min(1000)));
        }
        Tok::Text(s) if para_depth > 0 => out.push_str(&decode_entities(s)),
        _ => {}
    });
    out
}

/// One slide of a pptx -> text
pub(crate) fn pptx_slide_text(xml: &str) -> String {
    let mut out = String::new();
    let mut in_t = false;
    for_each_token(xml, |t| match t {
        Tok::Open { name: "a:t", .. } => in_t = true,
        Tok::Close("a:t") => in_t = false,
        Tok::Close("a:p") => out.push('\n'),
        Tok::Open { name: "a:br", .. } => out.push('\n'),
        Tok::Text(s) if in_t => out.push_str(&decode_entities(s)),
        _ => {}
    });
    out
}

/// XHTML (epub chapter) -> text
pub(crate) fn xhtml_text(xml: &str) -> String {
    const BLOCKS: [&str; 12] = ["p", "div", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "section"];
    let mut out = String::new();
    let mut skip = 0usize; // inside <script>/<style>/<head>
    for_each_token(xml, |t| match t {
        Tok::Open { name, self_closing, .. } => {
            let n = name.rsplit(':').next().unwrap_or(name);
            if matches!(n, "script" | "style" | "head") && !self_closing {
                skip += 1;
            } else if n == "br" {
                out.push('\n');
            }
        }
        Tok::Close(name) => {
            let n = name.rsplit(':').next().unwrap_or(name);
            if matches!(n, "script" | "style" | "head") {
                skip = skip.saturating_sub(1);
            } else if BLOCKS.contains(&n) {
                out.push('\n');
            }
        }
        Tok::Text(s) if skip == 0 => {
            let d = decode_entities(s);
            let collapsed = d.split_whitespace().collect::<Vec<_>>().join(" ");
            if !collapsed.is_empty() {
                if !out.is_empty() && !out.ends_with('\n') && d.starts_with(char::is_whitespace) {
                    out.push(' ');
                }
                out.push_str(&collapsed);
                if d.ends_with(char::is_whitespace) {
                    out.push(' ');
                }
            }
        }
        _ => {}
    });
    out
}

/// `xl/sharedStrings.xml` -> list of strings
pub(crate) fn shared_strings(xml: &str) -> Vec<String> {
    let mut list = Vec::new();
    let mut current = String::new();
    let mut in_t = false;
    for_each_token(xml, |t| match t {
        Tok::Open { name: "si", .. } => current.clear(),
        Tok::Open { name: "t", .. } => in_t = true,
        Tok::Close("t") => in_t = false,
        Tok::Close("si") => list.push(std::mem::take(&mut current)),
        Tok::Text(s) if in_t => current.push_str(&decode_entities(s)),
        _ => {}
    });
    list
}

/// `A` -> 0, `B` -> 1, `AA` -> 26 (from a cell reference like `AB12`)
pub(crate) fn column_index(cell_ref: &str) -> usize {
    let mut n = 0usize;
    for c in cell_ref.chars().take_while(|c| c.is_ascii_alphabetic()) {
        n = n * 26 + (c.to_ascii_uppercase() as usize - 'A' as usize + 1);
    }
    n.saturating_sub(1)
}

fn csv_field(v: &str) -> String {
    if v.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

/// A worksheet -> CSV
pub(crate) fn sheet_csv(xml: &str, shared: &[String]) -> String {
    let mut out = String::new();
    let mut row: Vec<String> = Vec::new();
    let mut last_row = 0usize;
    let mut cell_col = 0usize;
    let mut cell_type = String::new();
    let mut cell_value = String::new();
    let mut in_v = false;
    let mut in_inline_t = false;

    for_each_token(xml, |t| match t {
        Tok::Open { name: "row", attrs, .. } => {
            let r = attr(attrs, "r").and_then(|v| v.parse::<usize>().ok()).unwrap_or(last_row + 1);
            for _ in last_row + 1..r.min(last_row + 10_001) {
                out.push('\n');
            }
            last_row = r;
            row.clear();
        }
        Tok::Open { name: "c", attrs, .. } => {
            cell_col = attr(attrs, "r").map(column_index).unwrap_or(row.len());
            cell_type = attr(attrs, "t").unwrap_or("").to_string();
            cell_value.clear();
        }
        Tok::Open { name: "v", .. } => in_v = true,
        Tok::Close("v") => in_v = false,
        Tok::Open { name: "t", .. } => in_inline_t = true,
        Tok::Close("t") => in_inline_t = false,
        Tok::Text(s) if in_v || in_inline_t => cell_value.push_str(&decode_entities(s)),
        Tok::Close("c") => {
            let value = match cell_type.as_str() {
                "s" => cell_value.trim().parse::<usize>().ok().and_then(|i| shared.get(i)).cloned().unwrap_or_default(),
                "b" => if cell_value.trim() == "1" { "TRUE".into() } else { "FALSE".into() },
                _ => cell_value.clone(),
            };
            if row.len() <= cell_col {
                row.resize(cell_col.min(16_383) + 1, String::new());
            }
            if let Some(slot) = row.get_mut(cell_col) {
                *slot = value;
            }
        }
        Tok::Close("row") => {
            out.push_str(&row.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(","));
            out.push('\n');
        }
        _ => {}
    });
    out
}

// ------------------------------------------------------------------ zip I/O

fn read_part(archive: &mut ZipArchive<File>, name: &str) -> Result<String> {
    let file = archive
        .by_name(name)
        .map_err(|e| fail(format!("'{name}' not found in the document: {e}")))?;
    let mut text = String::new();
    file.take(MAX_PART)
        .read_to_string(&mut text)
        .map_err(|e| fail(format!("cannot read '{name}': {e}")))?;
    Ok(text)
}

/// Names of archive entries matching `prefix` + number + `suffix`, sorted by number.
fn numbered_parts(archive: &ZipArchive<File>, prefix: &str, suffix: &str) -> Vec<String> {
    let mut parts: Vec<(usize, String)> = archive
        .file_names()
        .filter_map(|n| {
            let num = n.strip_prefix(prefix)?.strip_suffix(suffix)?.parse::<usize>().ok()?;
            Some((num, n.to_string()))
        })
        .collect();
    parts.sort();
    parts.into_iter().map(|(_, n)| n).collect()
}

fn extract(job: &EngineJob) -> Result<String> {
    let mut archive = ZipArchive::new(File::open(&job.input)?).map_err(|e| fail(format!("not a valid zip container: {e}")))?;
    match job.from.as_str() {
        "docx" => Ok(docx_text(&read_part(&mut archive, "word/document.xml")?)),
        "odt" | "odp" => Ok(odf_text(&read_part(&mut archive, "content.xml")?)),
        "pptx" => {
            let slides = numbered_parts(&archive, "ppt/slides/slide", ".xml");
            if slides.is_empty() {
                return Err(fail("no slides found"));
            }
            let mut out = String::new();
            for (i, name) in slides.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                out.push_str(&format!("--- Slide {} ---\n", i + 1));
                out.push_str(&pptx_slide_text(&read_part(&mut archive, name)?));
            }
            Ok(out)
        }
        "epub" => {
            let mut chapters: Vec<String> = archive
                .file_names()
                .filter(|n| {
                    let l = n.to_ascii_lowercase();
                    l.ends_with(".xhtml") || l.ends_with(".html") || l.ends_with(".htm")
                })
                .map(str::to_string)
                .collect();
            chapters.sort();
            if chapters.is_empty() {
                return Err(fail("no chapters found in the epub"));
            }
            let mut out = String::new();
            for name in chapters {
                out.push_str(&xhtml_text(&read_part(&mut archive, &name)?));
                out.push('\n');
            }
            Ok(out)
        }
        "xlsx" => {
            let sheet = int_option(ID, &job.options, "sheet", 1, 1, 10_000)? as usize;
            let shared = match read_part(&mut archive, "xl/sharedStrings.xml") {
                Ok(xml) => shared_strings(&xml),
                Err(_) => Vec::new(), // workbooks without text cells have no shared strings
            };
            let sheets = numbered_parts(&archive, "xl/worksheets/sheet", ".xml");
            let name = sheets
                .iter()
                .find(|n| n.ends_with(&format!("sheet{sheet}.xml")))
                .or_else(|| sheets.first())
                .ok_or_else(|| fail("no worksheets found"))?
                .clone();
            Ok(sheet_csv(&read_part(&mut archive, &name)?, &shared))
        }
        other => Err(fail(format!("unsupported source format {other}"))),
    }
}

impl ConversionEngine for OfficeTextEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: ID.into(),
            name: "Built-in office text extractor".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
            kind: EngineKind::Builtin,
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        let mut caps: Vec<Capability> = ["docx", "odt", "pptx", "odp", "epub"]
            .iter()
            .map(|f| Capability::new(*f, "txt", 40).lossy())
            .collect();
        caps.push(Capability::new("xlsx", "csv", 40).lossy());
        caps
    }

    fn convert(&self, job: &EngineJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        ctx.progress.report(0.1, Some("extracting text"));
        let text = extract(job)?;
        ctx.cancel.check()?;
        std::fs::write(&job.output, text.as_bytes())?;
        ctx.progress.report(1.0, None);
        Ok(EngineOutput {
            output: job.output.clone(),
            bytes_written: text.len() as u64,
            warnings: vec!["layout, images and formatting are not preserved".into()],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docx_paragraphs_tabs_and_entities() {
        let xml = r#"<w:document><w:body><w:p><w:r><w:t>Hello &amp; </w:t></w:r><w:r><w:t xml:space="preserve">world</w:t></w:r></w:p>
            <w:p><w:r><w:t>A</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>B</w:t></w:r></w:p></w:body></w:document>"#;
        assert_eq!(docx_text(xml), "Hello & world\nA\tB\n");
    }

    #[test]
    fn odf_text_handles_spaces_and_breaks() {
        let xml = r#"<office:text>
            <text:p>one<text:s text:c="2"/>two<text:line-break/>three</text:p>
            <text:h text:outline-level="1">Title</text:h></office:text>"#;
        assert_eq!(odf_text(xml), "one  two\nthree\nTitle\n");
    }

    #[test]
    fn pptx_and_xhtml() {
        assert_eq!(pptx_slide_text("<p:sld><a:p><a:r><a:t>Hi</a:t></a:r></a:p><a:p><a:r><a:t>There</a:t></a:r></a:p></p:sld>"), "Hi\nThere\n");
        let html = "<html><head><title>x</title></head><body><h1>Title</h1><p>Some <b>bold</b> text</p></body></html>";
        assert_eq!(xhtml_text(html), "Title\nSome bold text\n");
    }

    #[test]
    fn xlsx_to_csv() {
        let shared = shared_strings("<sst><si><t>name</t></si><si><r><t>a,</t><t>b</t></r></si></sst>");
        assert_eq!(shared, vec!["name", "a,b"]);
        let sheet = r#"<worksheet><sheetData>
            <row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1"><v>3.5</v></c></row>
            <row r="3"><c r="B3" t="s"><v>1</v></c><c r="C3" t="b"><v>1</v></c></row>
            </sheetData></worksheet>"#;
        assert_eq!(sheet_csv(sheet, &shared), "name,,3.5\n\n,\"a,b\",TRUE\n");
    }

    #[test]
    fn column_letters() {
        assert_eq!(column_index("A1"), 0);
        assert_eq!(column_index("Z9"), 25);
        assert_eq!(column_index("AA10"), 26);
    }
}
