//! Text from non-PDF formats: xlsx/xls (own reader + calamine), docx/pptx, html, plain text.

use quick_xml::events::Event;
use quick_xml::Reader;
use std::io::{Cursor, Read};

use crate::pdf::MAX_STREAM;
use crate::text::{decode_text, ws};

type Zip<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

fn open_zip(content: &[u8]) -> Result<Zip<'_>, String> {
    zip::ZipArchive::new(Cursor::new(content)).map_err(|e| e.to_string())
}

/// Read one archive member (capped at `MAX_STREAM`) and reject XML that carries a DTD.
fn member(book: &mut Zip<'_>, name: &str) -> Result<Vec<u8>, String> {
    let mut file = book.by_name(name).map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    file.by_ref()
        .take(MAX_STREAM as u64)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    let head = &data[..data.len().min(4096)];
    if memchr::memmem::find(&head.to_ascii_uppercase(), b"<!DOCTYPE").is_some()
        || memchr::memmem::find(&data.to_ascii_uppercase(), b"<!ENTITY").is_some()
    {
        return Err("XML with a DTD is not accepted.".into());
    }
    Ok(data)
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn attr_value(e: &quick_xml::events::BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| local(a.key.as_ref()) == key && !a.key.as_ref().starts_with("xmlns"))
        .and_then(|a| {
            a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()
                .map(|v| v.into_owned())
        })
}

/// Text of a character (`&#38;`) or predefined (`&amp;`) entity reference, which the reader
/// reports apart from the surrounding text. Any other entity is an error: a DTD, which could
/// define one, is rejected in [`member`].
fn ref_text(r: &quick_xml::events::BytesRef<'_>) -> Result<String, String> {
    if let Some(c) = r.resolve_char_ref().map_err(xml_err)? {
        Ok(c.to_string())
    } else if let Some(s) = quick_xml::escape::resolve_predefined_entity(r) {
        Ok(s.to_owned())
    } else {
        Err(format!("XML parse error: unknown entity &{};", &**r))
    }
}

fn xml_err(e: quick_xml::Error) -> String {
    format!("XML parse error: {e}")
}

fn shared_strings(data: &[u8]) -> Result<Vec<String>, String> {
    let mut reader = Reader::from_reader(data);
    let mut buf = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut out = Vec::new();
    let mut current: Option<String> = None;
    loop {
        match reader.read_event_into(&mut buf).map_err(xml_err)? {
            Event::Start(e) => {
                let name = local(e.name().as_ref()).to_owned();
                if name == "si" && stack.len() == 1 {
                    current = Some(String::new());
                }
                stack.push(name);
            }
            Event::Empty(e) => {
                if local(e.name().as_ref()) == "si" && stack.len() == 1 {
                    out.push(String::new());
                }
            }
            Event::Text(t) => {
                if let (Some(cur), Some(last)) = (current.as_mut(), stack.last()) {
                    if last == "t" {
                        cur.push_str(&t.xml10_content());
                    }
                }
            }
            Event::GeneralRef(r) => {
                if let (Some(cur), Some(last)) = (current.as_mut(), stack.last()) {
                    if last == "t" {
                        cur.push_str(&ref_text(&r)?);
                    }
                }
            }
            Event::CData(t) => {
                if let (Some(cur), Some(last)) = (current.as_mut(), stack.last()) {
                    if last == "t" {
                        cur.push_str(&t);
                    }
                }
            }
            Event::End(_) => {
                if let Some(name) = stack.pop() {
                    if name == "si" && stack.len() == 1 {
                        out.push(current.take().unwrap_or_default());
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

/// Append the rows of one worksheet as tab separated lines.
fn sheet_lines(data: &[u8], shared: &[String], lines: &mut Vec<String>) -> Result<(), String> {
    let mut reader = Reader::from_reader(data);
    let mut buf = Vec::new();
    let mut depth = 0usize;
    let mut row_depth: Option<usize> = None;
    let mut cells: Vec<String> = Vec::new();
    // (depth of the cell element, type attribute, accumulated value)
    let mut cell: Option<(usize, Option<String>, String)> = None;
    let mut inner: Vec<String> = Vec::new();

    fn finish_cell(
        cell: &mut Option<(usize, Option<String>, String)>,
        cells: &mut Vec<String>,
        shared: &[String],
    ) {
        if let Some((_, kind, mut value)) = cell.take() {
            if kind.as_deref() == Some("s")
                && !value.is_empty()
                && value.bytes().all(|b| b.is_ascii_digit())
            {
                if let Some(s) = value.parse::<usize>().ok().and_then(|i| shared.get(i)) {
                    value = s.clone();
                }
            }
            cells.push(value);
        }
    }

    loop {
        let event = reader.read_event_into(&mut buf).map_err(xml_err)?;
        match event {
            Event::Start(e) => {
                depth += 1;
                let name = local(e.name().as_ref()).to_owned();
                if row_depth.is_none() && name == "row" {
                    row_depth = Some(depth);
                    cells.clear();
                } else if row_depth.is_some_and(|d| depth == d + 1) {
                    cell = Some((depth, attr_value(&e, "t"), String::new()));
                    inner.clear();
                } else if cell.is_some() {
                    inner.push(name);
                }
            }
            Event::Empty(e) => {
                let name = local(e.name().as_ref()).to_owned();
                if row_depth.is_none() && name == "row" {
                    lines.push(String::new());
                } else if row_depth.is_some_and(|d| depth == d) {
                    cells.push(String::new());
                }
            }
            Event::Text(_) | Event::GeneralRef(_) => {
                if let Some((_, _, value)) = cell.as_mut() {
                    let in_value = match inner.last() {
                        Some(n) => n == "v" || n == "t",
                        None => false,
                    };
                    if in_value {
                        match &event {
                            Event::Text(t) => value.push_str(&t.xml10_content()),
                            Event::GeneralRef(r) => value.push_str(&ref_text(r)?),
                            _ => {}
                        }
                    }
                }
            }
            Event::End(_) => {
                if cell.as_ref().is_some_and(|c| c.0 == depth) {
                    finish_cell(&mut cell, &mut cells, shared);
                    inner.clear();
                } else if cell.is_some() {
                    inner.pop();
                } else if row_depth == Some(depth) {
                    lines.push(cells.join("\t"));
                    cells.clear();
                    row_depth = None;
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(())
}

fn xlsx_own(content: &[u8]) -> Result<String, String> {
    let mut book = open_zip(content)?;
    let names: Vec<String> = book
        .file_names()
        .filter_map(Result::ok)
        .map(|n| n.into_owned())
        .collect();
    let shared = if names.iter().any(|n| n == "xl/sharedStrings.xml") {
        shared_strings(&member(&mut book, "xl/sharedStrings.xml")?)?
    } else {
        Vec::new()
    };
    let mut sheets: Vec<&String> = names
        .iter()
        .filter(|n| {
            n.strip_prefix("xl/worksheets/sheet")
                .and_then(|r| r.strip_suffix(".xml"))
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    sheets.sort();
    let mut lines = Vec::new();
    for name in sheets {
        sheet_lines(&member(&mut book, name)?, &shared, &mut lines)?;
    }
    Ok(ws(&lines.join("\n")))
}

/// Text of every sheet through `calamine` (also reads legacy `.xls`).
fn calamine_text(content: &[u8]) -> Result<String, String> {
    use calamine::{open_workbook_auto_from_rs, Reader as _};
    let mut book = open_workbook_auto_from_rs(Cursor::new(content)).map_err(|e| e.to_string())?;
    let mut lines = Vec::new();
    for (_, range) in book.worksheets() {
        for row in range.rows() {
            let cells: Vec<String> = row.iter().map(|c| c.to_string()).collect();
            lines.push(cells.join("\t"));
        }
    }
    Ok(ws(&lines.join("\n")))
}

/// Text of an xlsx workbook: built-in reader (tolerant of odd packaging), `calamine` as backup.
pub fn xlsx_text(content: &[u8]) -> Result<String, String> {
    match xlsx_own(content) {
        Ok(t) if !t.is_empty() => Ok(t),
        first => match calamine_text(content) {
            Ok(t) if !t.is_empty() => Ok(t),
            _ => first,
        },
    }
}

/// Text of a legacy Excel workbook (`.xls`) through `calamine`.
pub fn xls_text(content: &[u8]) -> Result<String, String> {
    calamine_text(content)
}

/// Paragraph text of docx (`word/`) or pptx (`ppt/slides/`) members.
pub fn ooxml_text(content: &[u8], prefix: &str) -> Result<String, String> {
    let mut book = open_zip(content)?;
    let mut names: Vec<String> = book
        .file_names()
        .filter_map(Result::ok)
        .filter(|n| n.starts_with(prefix) && n.ends_with(".xml"))
        .map(|n| n.into_owned())
        .collect();
    names.sort();
    let mut out = String::new();
    for name in names {
        let data = member(&mut book, &name)?;
        let mut reader = Reader::from_reader(data.as_slice());
        let mut buf = Vec::new();
        let mut in_t = false;
        loop {
            match reader.read_event_into(&mut buf).map_err(xml_err)? {
                Event::Start(e) => match local(e.name().as_ref()) {
                    "p" => out.push('\n'),
                    "t" => in_t = true,
                    "tab" | "br" => out.push(' '),
                    _ => in_t = false,
                },
                Event::Empty(e) => match local(e.name().as_ref()) {
                    "p" => out.push('\n'),
                    "tab" | "br" => out.push(' '),
                    _ => {}
                },
                Event::Text(t) if in_t => out.push_str(&t.xml10_content()),
                Event::GeneralRef(r) if in_t => out.push_str(&ref_text(&r)?),
                Event::CData(t) if in_t => out.push_str(&t),
                Event::End(_) => in_t = false,
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
        }
    }
    Ok(ws(&out))
}

const BREAKS: [&str; 11] = [
    "tr", "p", "br", "div", "li", "table", "h1", "h2", "h3", "h4", "h5",
];

fn is_break(tag: &str) -> bool {
    BREAKS.contains(&tag) || tag == "h6"
}

/// Visible text of an HTML document; table rows and block tags become line breaks, cells tabs.
pub fn html_text(content: &[u8]) -> String {
    let src = decode_text(content);
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len() / 2);
    let mut i = 0;
    let n = bytes.len();
    while i < n {
        let Some(rel) = memchr::memchr(b'<', &bytes[i..]) else {
            out.push_str(&html_escape::decode_html_entities(&src[i..]));
            break;
        };
        out.push_str(&html_escape::decode_html_entities(&src[i..i + rel]));
        i += rel;
        let rest = &src[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").map_or(rest.len(), |e| e + 3);
            continue;
        }
        let closing = rest.starts_with("</");
        let name_at = if closing { 2 } else { 1 };
        let starts_tag = rest
            .as_bytes()
            .get(name_at)
            .is_some_and(u8::is_ascii_alphabetic);
        if !starts_tag {
            if rest.starts_with("<!") || rest.starts_with("<?") {
                i += rest.find('>').map_or(rest.len(), |e| e + 1);
            } else {
                out.push('<');
                i += 1;
            }
            continue;
        }
        // Find the end of the tag, honouring quoted attribute values.
        let tb = rest.as_bytes();
        let (mut j, mut quote) = (name_at, 0u8);
        while j < tb.len() {
            let b = tb[j];
            if quote != 0 {
                if b == quote {
                    quote = 0;
                }
            } else if b == b'"' || b == b'\'' {
                quote = b;
            } else if b == b'>' {
                break;
            }
            j += 1;
        }
        let tag_end = j.min(tb.len());
        let inner = &rest[name_at..tag_end];
        let name_len = inner
            .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .unwrap_or(inner.len());
        let tag = inner[..name_len].to_ascii_lowercase();
        let self_closing = inner.trim_end().ends_with('/');
        i += (tag_end + 1).min(rest.len());
        if closing {
            if is_break(&tag) {
                out.push('\n');
            }
            continue;
        }
        if tag == "script" || tag == "style" {
            if !self_closing {
                let lower = src[i..].to_ascii_lowercase();
                let close = format!("</{tag}");
                match lower.find(&close) {
                    Some(at) => {
                        i += at;
                        i += src[i..].find('>').map_or(src.len() - i, |e| e + 1);
                    }
                    None => i = n,
                }
            }
        } else if is_break(&tag) {
            out.push('\n');
            if self_closing {
                out.push('\n');
            }
        } else if tag == "td" || tag == "th" {
            out.push('\t');
        }
    }
    ws(&out)
}

/// Plain text (UTF-8 with BOM, else Windows-1254) with whitespace collapsed.
pub fn plain_text(content: &[u8]) -> String {
    ws(&decode_text(content))
}
