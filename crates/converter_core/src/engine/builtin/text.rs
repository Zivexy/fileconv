//! Tiny built-in engine: `txt <-> md` and `txt -> html`.
//! It exists mainly to exercise the engine API end-to-end without external tools.

use std::fs;

use crate::engine::{
    Capability, ConversionEngine, EngineContext, EngineDescriptor, EngineJob, EngineKind, EngineOutput,
};
use crate::error::{ConvError, Result};

pub struct TextEngine;

const ID: &str = "builtin.text";

impl TextEngine {
    fn fail(message: impl Into<String>) -> ConvError {
        ConvError::EngineFailed {
            engine: ID.into(),
            message: message.into(),
        }
    }
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn text_to_html(text: &str) -> String {
    let body: Vec<String> = text
        .split("\n\n")
        .filter(|p| !p.trim().is_empty())
        .map(|p| format!("<p>{}</p>", escape_html(p.trim_end()).replace('\n', "<br>\n")))
        .collect();
    format!(
        "<!DOCTYPE html>\n<html>\n<head><meta charset=\"utf-8\"></head>\n<body>\n{}\n</body>\n</html>\n",
        body.join("\n")
    )
}

impl ConversionEngine for TextEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: ID.into(),
            name: "Built-in text converter".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
            kind: EngineKind::Builtin,
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        vec![
            Capability::new("txt", "md", 1),
            Capability::new("md", "txt", 1),
            Capability::new("txt", "html", 2),
        ]
    }

    fn convert(&self, job: &EngineJob, ctx: &EngineContext<'_>) -> Result<EngineOutput> {
        ctx.cancel.check()?;
        ctx.progress.report(0.0, Some("reading"));

        let bytes = fs::read(&job.input)?;
        let text = String::from_utf8(bytes).map_err(|_| Self::fail("input is not valid UTF-8"))?;
        let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");

        let result = match (job.from.as_str(), job.to.as_str()) {
            ("txt", "md") | ("md", "txt") => text,
            ("txt", "html") => text_to_html(&text),
            (f, t) => return Err(Self::fail(format!("unsupported conversion {f} -> {t}"))),
        };

        ctx.cancel.check()?;
        fs::write(&job.output, result.as_bytes())?;
        ctx.progress.report(1.0, Some("written"));
        Ok(EngineOutput {
            output: job.output.clone(),
            bytes_written: result.len() as u64,
            warnings: Vec::new(),
        })
    }
}
