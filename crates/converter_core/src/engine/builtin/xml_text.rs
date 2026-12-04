//! A tiny, dependency-free XML tokenizer, just enough to pull text out of OOXML /
//! ODF / XHTML documents. It is not a validating parser.

use std::borrow::Cow;

#[derive(Debug, PartialEq)]
pub enum Tok<'a> {
    Open { name: &'a str, attrs: &'a str, self_closing: bool },
    Close(&'a str),
    /// Raw (still entity-encoded) character data; CDATA is delivered decoded.
    Text(&'a str),
    Cdata(&'a str),
}

/// Calls `f` for every token in `xml`.
pub fn for_each_token<'a>(xml: &'a str, mut f: impl FnMut(Tok<'a>)) {
    let bytes = xml.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            let end = xml[i..].find('<').map(|p| i + p).unwrap_or(xml.len());
            f(Tok::Text(&xml[i..end]));
            i = end;
            continue;
        }
        let rest = &xml[i..];
        if rest.starts_with("<!--") {
            i = rest.find("-->").map(|p| i + p + 3).unwrap_or(xml.len());
        } else if rest.starts_with("<![CDATA[") {
            let end = rest.find("]]>").map(|p| i + p).unwrap_or(xml.len());
            f(Tok::Cdata(&xml[i + 9..end]));
            i = (end + 3).min(xml.len());
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            i = rest.find('>').map(|p| i + p + 1).unwrap_or(xml.len());
        } else {
            // find the closing '>' while respecting quoted attribute values
            let mut quote: Option<u8> = None;
            let mut j = i + 1;
            while j < bytes.len() {
                let c = bytes[j];
                match quote {
                    Some(q) if c == q => quote = None,
                    Some(_) => {}
                    None if c == b'"' || c == b'\'' => quote = Some(c),
                    None if c == b'>' => break,
                    None => {}
                }
                j += 1;
            }
            let body = &xml[i + 1..j.min(xml.len())];
            if let Some(name) = body.strip_prefix('/') {
                f(Tok::Close(name.trim()));
            } else {
                let self_closing = body.ends_with('/');
                let body = body.trim_end_matches('/');
                let split = body.find(|c: char| c.is_whitespace()).unwrap_or(body.len());
                f(Tok::Open {
                    name: &body[..split],
                    attrs: &body[split..],
                    self_closing,
                });
            }
            i = (j + 1).min(xml.len());
        }
    }
}

/// Value of attribute `name` in an attribute string (`a="1" b='2'`).
pub fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(pos) = attrs[from..].find(name) {
        let start = from + pos;
        let before_ok = start == 0 || attrs.as_bytes()[start - 1].is_ascii_whitespace();
        let after = &attrs[start + name.len()..];
        let after_trim = after.trim_start();
        if before_ok && after_trim.starts_with('=') {
            let v = after_trim[1..].trim_start();
            let q = v.chars().next()?;
            if q == '"' || q == '\'' {
                let inner = &v[1..];
                return inner.find(q).map(|e| &inner[..e]);
            }
        }
        from = start + name.len();
    }
    None
}

/// Decodes `&amp; &lt; &gt; &quot; &apos; &#N; &#xH;`.
pub fn decode_entities(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        match rest.find(';') {
            Some(e) if e <= 10 => {
                let ent = &rest[1..e];
                let decoded = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => ent
                        .strip_prefix("#x")
                        .or_else(|| ent.strip_prefix("#X"))
                        .and_then(|h| u32::from_str_radix(h, 16).ok())
                        .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                        .and_then(char::from_u32),
                };
                match decoded {
                    Some(c) => {
                        out.push(c);
                        rest = &rest[e + 1..];
                    }
                    None => {
                        out.push('&');
                        rest = &rest[1..];
                    }
                }
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_and_decodes() {
        let mut seen = Vec::new();
        for_each_token(r#"<?xml version="1.0"?><a x="1>2"><b/>t &amp; &#65;&#x42;<![CDATA[<raw>]]></a>"#, |t| {
            seen.push(match t {
                Tok::Open { name, attrs, self_closing } => format!("open:{name}:{}:{self_closing}", attrs.trim()),
                Tok::Close(n) => format!("close:{n}"),
                Tok::Text(t) => format!("text:{}", decode_entities(t)),
                Tok::Cdata(t) => format!("cdata:{t}"),
            });
        });
        assert_eq!(
            seen,
            vec![
                "open:a:x=\"1>2\":false",
                "open:b::true",
                "text:t & AB",
                "cdata:<raw>",
                "close:a"
            ]
        );
    }

    #[test]
    fn reads_attributes() {
        assert_eq!(attr(r#" r="B3" t='s'"#, "r"), Some("B3"));
        assert_eq!(attr(r#" r="B3" t='s'"#, "t"), Some("s"));
        assert_eq!(attr(r#" xr="B3""#, "r"), None);
        assert_eq!(attr("", "r"), None);
    }

    #[test]
    fn unknown_entities_stay() {
        assert_eq!(decode_entities("a &foo; b & c"), "a &foo; b & c");
    }
}
