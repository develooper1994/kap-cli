//! PDF structure and text.
//!
//! `pdf_info` and the fallback text extractor are a tolerant byte-level scan (same heuristics as
//! the Python reference, never needs a valid xref table). Text is first tried with `lopdf`
//! (proper fonts/encodings) unless a stream hit a decompression cap, then the scan is used.

use flate2::{Decompress, FlushDecompress, Status};
use regex::bytes::Regex;
use serde::Serialize;
use std::borrow::Cow;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::LazyLock;

use crate::text::{cp1254, is_py_space, ws};

/// Output cap for one decompressed stream.
pub const MAX_STREAM: usize = 20 * 1024 * 1024;
/// Output cap for all streams of one file.
pub const MAX_TOTAL: usize = 200 * 1024 * 1024;
/// Character budget for extracted text.
const MAX_TEXT: usize = 2_000_000;
/// Files larger than this are never handed to `lopdf`.
const MAX_LOPDF_INPUT: usize = 128 * 1024 * 1024;

/// Decompression limits of one scan.
#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub stream: usize,
    pub total: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            stream: MAX_STREAM,
            total: MAX_TOTAL,
        }
    }
}

/// Facts about a PDF found without rendering it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PdfInfo {
    /// Page count (`/Type /Page` objects, else the largest `/Count`).
    pub pages: u64,
    /// `/Encrypt` appears in the file.
    pub encrypted: bool,
    /// A font resource or text-showing operators were found.
    pub has_text: bool,
    /// Number of image XObjects.
    pub images: u64,
    /// Images but no text layer.
    pub scanned: bool,
}

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).expect("static regex"));
    };
}

re!(OBJ, r"(?s-u)\d+\s+\d+\s+obj\b.*?(?:endobj|\z)");
re!(STREAM, r"(?-u)stream\r?\n");
re!(TEXT_OPS_A, r"(?-u)[)>\]]\s*(?:Tj|TJ)");
re!(TEXT_OPS_B, r#"(?-u)\)\s*['"]"#);
re!(PAGE, r"(?-u)/Type\s*/Page");
re!(FONT_A, r"(?-u)/Type\s*/Font");
re!(FONT_B, r"(?-u)/Font\s*<<|/Font\s+\d+\s+\d+\s+R");
re!(IMAGE, r"(?-u)/Subtype\s*/Image");
re!(COUNT, r"(?-u)/Count\s+(\d+)");

fn has(hay: &[u8], needle: &[u8]) -> bool {
    memchr::memmem::find(hay, needle).is_some()
}

/// Number of matches not followed by an ASCII letter (emulates `(?![A-Za-z])`).
fn count_word(re: &Regex, hay: &[u8]) -> usize {
    re.find_iter(hay)
        .filter(|m| !hay.get(m.end()).is_some_and(u8::is_ascii_alphabetic))
        .count()
}

fn text_ops(stream: &[u8]) -> bool {
    count_word(&TEXT_OPS_A, stream) > 0 || TEXT_OPS_B.is_match(stream)
}

/// Inflate with a hard output cap; keeps whatever was decoded before an error.
/// The flag tells whether the cap cut the output.
pub(crate) fn inflate(data: &[u8], cap: usize) -> (Vec<u8>, bool) {
    if cap == 0 {
        return (Vec::new(), !data.is_empty());
    }
    let mut decoder = Decompress::new(true);
    let mut out: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 32 * 1024];
    loop {
        let room = cap - out.len();
        if room == 0 {
            return (out, true);
        }
        let take = room.min(buf.len());
        let (in_before, out_before) = (decoder.total_in(), decoder.total_out());
        let consumed = usize::try_from(in_before).map_or(data.len(), |n| n.min(data.len()));
        let status = decoder.decompress(&data[consumed..], &mut buf[..take], FlushDecompress::None);
        let produced =
            usize::try_from(decoder.total_out() - out_before).map_or(take, |n| n.min(take));
        out.extend_from_slice(&buf[..produced]);
        match status {
            Ok(Status::StreamEnd) | Err(_) => return (out, false),
            Ok(_) => {
                if produced == 0 && decoder.total_in() == in_before {
                    return (out, false);
                }
            }
        }
    }
}

/// Walk all objects calling `visit(head, decoded_stream)`; returns whether any decompression
/// cap was hit (output cut) so the caller may distrust further decoders.
fn scan(content: &[u8], lim: Limits, mut visit: impl FnMut(&[u8], Option<&[u8]>)) -> bool {
    let mut total = 0usize;
    let mut truncated = false;
    for m in OBJ.find_iter(content) {
        let whole = &content[m.start()..m.end()];
        let Some(obj_at) = memchr::memmem::find(whole, b"obj") else {
            continue;
        };
        let start = obj_at + 3;
        let end = if whole.ends_with(b"endobj") {
            whole.len() - 6
        } else {
            whole.len()
        }
        .max(start);
        let body = &whole[start..end];
        let Some(found) = STREAM.find(body) else {
            visit(body, None);
            continue;
        };
        let head = &body[..found.start()];
        let mut raw = &body[found.end()..];
        if let Some(e) = memchr::memmem::rfind(raw, b"endstream") {
            raw = &raw[..e];
        }
        let left = lim.total.saturating_sub(total);
        let mut data: Option<Cow<[u8]>> = None;
        let is_image = count_word(&IMAGE, head) > 0;
        if is_image || has(head, b"/XRef") {
            // Not decoded; still probe xref streams so other decoders can be warned off.
            if !is_image && has(head, b"/FlateDecode") && inflate(raw, lim.stream).1 {
                truncated = true;
            }
        } else if has(head, b"/FlateDecode") {
            let (out, cut) = inflate(raw, lim.stream.min(left));
            truncated |= cut;
            data = Some(Cow::Owned(out));
        } else if !has(head, b"/Filter") {
            let n = lim.stream.min(left);
            truncated |= raw.len() > n;
            data = Some(Cow::Borrowed(&raw[..raw.len().min(n)]));
        }
        total += data.as_ref().map_or(0, |d| d.len());
        match data {
            Some(d) if has(head, b"/ObjStm") => {
                let mut joined = head.to_vec();
                joined.push(b'\n');
                joined.extend_from_slice(&d);
                visit(&joined, None);
            }
            Some(d) => visit(head, Some(&d)),
            None => visit(head, None),
        }
    }
    truncated
}

struct Pass {
    info: PdfInfo,
    text: String,
    truncated: bool,
}

fn pass(content: &[u8], lim: Limits, want_text: bool) -> Pass {
    let mut info = PdfInfo {
        encrypted: has(content, b"/Encrypt"),
        ..PdfInfo::default()
    };
    let (mut count, mut fonts, mut ops) = (0u64, false, false);
    let mut parts: Vec<String> = Vec::new();
    let mut used = 0usize;
    let truncated = scan(content, lim, |head, stream| {
        if has(head, b"/Pages") {
            for c in COUNT.captures_iter(head) {
                let n = std::str::from_utf8(&c[1])
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(u64::MAX);
                count = count.max(n);
            }
        }
        info.pages += count_word(&PAGE, head) as u64;
        info.images += count_word(&IMAGE, head) as u64;
        fonts = fonts || count_word(&FONT_A, head) > 0 || FONT_B.is_match(head);
        if let Some(s) = stream {
            if !s.is_empty() && has(s, b"BT") {
                let has_ops = text_ops(s);
                ops = ops || has_ops;
                if want_text && has_ops && used < MAX_TEXT {
                    let part = stream_text(s, MAX_TEXT - used);
                    used += part.chars().count();
                    parts.push(part);
                }
            }
        }
    });
    if info.pages == 0 {
        info.pages = count;
    }
    info.has_text = ops || fonts;
    info.scanned = info.images > 0 && !info.has_text;
    let text = if want_text {
        ws(&parts.join("\n"))
    } else {
        String::new()
    };
    Pass {
        info,
        text,
        truncated,
    }
}

/// Page count, encryption, text layer and image counts. Never panics.
pub fn pdf_info(content: &[u8]) -> PdfInfo {
    catch_unwind(AssertUnwindSafe(|| {
        pass(content, Limits::default(), false).info
    }))
    .unwrap_or_default()
}

/// Info and the scan-based text in one pass (used by `analyse`), plus the truncation flag.
pub(crate) fn info_and_text(content: &[u8]) -> (PdfInfo, String, bool) {
    match catch_unwind(AssertUnwindSafe(|| pass(content, Limits::default(), true))) {
        Ok(p) => (p.info, p.text, p.truncated),
        Err(_) => (PdfInfo::default(), String::new(), true),
    }
}

// ---------------------------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------------------------

enum Item {
    S(String),
    F(f64),
}

fn pdf_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn decode_string(raw: &[u8]) -> String {
    if raw.starts_with(b"\xfe\xff") {
        let units = raw[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]));
        return char::decode_utf16(units).filter_map(Result::ok).collect();
    }
    let stripped: Vec<u8> = raw.iter().copied().filter(|&b| b != 0).collect();
    cp1254(&stripped, true)
}

/// Read a literal string whose opening `(` is already consumed; returns bytes and next position.
fn literal(data: &[u8], mut pos: usize) -> (Vec<u8>, usize) {
    let n = data.len();
    let mut out = Vec::new();
    let mut depth = 1;
    while pos < n {
        let c = data[pos];
        pos += 1;
        if c == b'\\' && pos < n {
            let c = data[pos];
            pos += 1;
            if (b'0'..=b'7').contains(&c) {
                let mut v = u32::from(c - b'0');
                let mut len = 1;
                while pos < n && len < 3 && (b'0'..=b'7').contains(&data[pos]) {
                    v = v * 8 + u32::from(data[pos] - b'0');
                    pos += 1;
                    len += 1;
                }
                out.push((v & 0xff) as u8);
            } else if c == 10 || c == 13 {
                if c == 13 && pos < n && data[pos] == 10 {
                    pos += 1;
                }
            } else {
                out.push(match c {
                    b'n' => 10,
                    b'r' => 13,
                    b't' => 9,
                    b'b' => 8,
                    b'f' => 12,
                    other => other,
                });
            }
        } else if c == b'(' {
            depth += 1;
            out.push(c);
        } else if c == b')' {
            depth -= 1;
            if depth == 0 {
                break;
            }
            out.push(c);
        } else {
            out.push(c);
        }
    }
    (out, pos)
}

enum Tok<'a> {
    Lit,
    Hex(&'a [u8]),
    ArrOpen,
    ArrClose,
    Num(f64),
    Op(&'a [u8]),
    Ignore,
}

/// Next token at or after `pos` (whitespace skipped). On failure returns the position to resume.
fn next_token(data: &[u8], pos: usize) -> Result<(Tok<'_>, usize), usize> {
    let n = data.len();
    let mut p = pos;
    while p < n && pdf_ws(data[p]) {
        p += 1;
    }
    if p >= n {
        return Err(n);
    }
    let c = data[p];
    match c {
        b'(' => Ok((Tok::Lit, p + 1)),
        b'<' => {
            if data.get(p + 1) == Some(&b'<') {
                return Ok((Tok::Ignore, p + 2));
            }
            let mut q = p + 1;
            while q < n && (data[q].is_ascii_hexdigit() || pdf_ws(data[q])) {
                q += 1;
            }
            if q < n && data[q] == b'>' {
                Ok((Tok::Hex(&data[p + 1..q]), q + 1))
            } else {
                Err(p + 1)
            }
        }
        b'[' => Ok((Tok::ArrOpen, p + 1)),
        b']' => Ok((Tok::ArrClose, p + 1)),
        b'-' | b'+' | b'.' | b'0'..=b'9' => {
            let mut i = p;
            if c == b'-' || c == b'+' {
                i += 1;
            }
            let digits_at = i;
            while i < n && data[i].is_ascii_digit() {
                i += 1;
            }
            if i < n && data[i] == b'.' && data.get(i + 1).is_some_and(u8::is_ascii_digit) {
                i += 1;
                while i < n && data[i].is_ascii_digit() {
                    i += 1;
                }
            } else if i == digits_at {
                return Err(p + 1);
            }
            match std::str::from_utf8(&data[p..i])
                .ok()
                .and_then(|s| s.parse::<f64>().ok())
            {
                Some(v) => Ok((Tok::Num(v), i)),
                None => Err(p + 1),
            }
        }
        b'/' => {
            let mut i = p + 1;
            while i < n && !(pdf_ws(data[i]) || b"/()<>[]{}%".contains(&data[i])) {
                i += 1;
            }
            Ok((Tok::Ignore, i))
        }
        b'>' if data.get(p + 1) == Some(&b'>') => Ok((Tok::Ignore, p + 2)),
        b'%' => {
            let mut i = p + 1;
            while i < n && data[i] != b'\r' && data[i] != b'\n' {
                i += 1;
            }
            Ok((Tok::Ignore, i))
        }
        c if c.is_ascii_alphabetic() || matches!(c, b'*' | b'\'' | b'"') => {
            let mut i = p;
            while i < n && (data[i].is_ascii_alphabetic() || matches!(data[i], b'*' | b'\'' | b'"'))
            {
                i += 1;
            }
            Ok((Tok::Op(&data[p..i]), i))
        }
        _ => Err(p + 1),
    }
}

fn newline(lines: &mut Vec<String>, line: &mut Vec<String>) {
    if !line.is_empty() {
        lines.push(line.join(" "));
        line.clear();
    }
}

/// Best-effort text of one content stream (string operands of Tj/TJ/'/").
pub(crate) fn stream_text(data: &[u8], budget: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut line: Vec<String> = Vec::new();
    let mut pending: Vec<Item> = Vec::new();
    let mut array: Option<Vec<Item>> = None;
    let mut nums: Vec<f64> = Vec::new();
    let mut last_y: Option<f64> = None;
    let (mut pos, mut used) = (0usize, 0usize);

    while pos < data.len() && used < budget {
        let (tok, next) = match next_token(data, pos) {
            Ok(t) => t,
            Err(resume) => {
                pos = resume.max(pos + 1);
                continue;
            }
        };
        pos = next;
        match tok {
            Tok::Lit => {
                let (raw, after) = literal(data, pos);
                pos = after;
                let item = Item::S(decode_string(&raw));
                array.as_mut().unwrap_or(&mut pending).push(item);
            }
            Tok::Hex(h) => {
                let mut digits: Vec<u8> = h.iter().copied().filter(|b| !pdf_ws(*b)).collect();
                if digits.len() % 2 == 1 {
                    digits.push(b'0');
                }
                let hex = |b: u8| {
                    (b as char)
                        .to_digit(16)
                        .and_then(|d| u8::try_from(d).ok())
                        .unwrap_or(0)
                };
                let bytes: Vec<u8> = digits
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| hex(p[0]) * 16 + hex(p[1]))
                    .collect();
                array
                    .as_mut()
                    .unwrap_or(&mut pending)
                    .push(Item::S(decode_string(&bytes)));
            }
            Tok::ArrOpen => array = Some(Vec::new()),
            Tok::ArrClose => {
                pending = array.take().unwrap_or_default();
            }
            Tok::Num(v) => match array.as_mut() {
                Some(a) => a.push(Item::F(v)),
                None => nums.push(v),
            },
            Tok::Ignore => {}
            Tok::Op(op) => {
                match op {
                    b"Tj" | b"'" | b"\"" | b"TJ" => {
                        if op == b"'" || op == b"\"" {
                            newline(&mut lines, &mut line);
                        }
                        let mut piece = String::new();
                        for item in &pending {
                            match item {
                                Item::F(f) => {
                                    if *f < -250.0 {
                                        piece.push(' ');
                                    }
                                }
                                Item::S(s) => piece.push_str(s),
                            }
                        }
                        if piece.chars().any(|c| !is_py_space(c)) {
                            used += piece.chars().count();
                            line.push(piece);
                        }
                    }
                    b"Td" | b"TD" => {
                        if nums.len() >= 2 && nums[nums.len() - 1].abs() > 0.01 {
                            newline(&mut lines, &mut line);
                        }
                    }
                    b"Tm" => {
                        if nums.len() >= 6 && last_y.is_none_or(|y| (nums[5] - y).abs() > 1.0) {
                            newline(&mut lines, &mut line);
                        }
                        if nums.len() >= 6 {
                            last_y = Some(nums[5]);
                        }
                    }
                    b"T*" | b"ET" => newline(&mut lines, &mut line),
                    b"ID" => {
                        if let Some(i) = memchr::memmem::find(&data[pos..], b"EI") {
                            pos += i;
                        }
                    }
                    _ => {}
                }
                pending.clear();
                nums.clear();
            }
        }
    }
    newline(&mut lines, &mut line);
    lines.join("\n")
}

/// Text through `lopdf` (fonts, encodings, ToUnicode). `None` when it fails or finds nothing.
fn lopdf_text(content: &[u8]) -> Option<String> {
    if content.len() > MAX_LOPDF_INPUT {
        return None;
    }
    let attempt = catch_unwind(AssertUnwindSafe(|| {
        let doc = lopdf::Document::load_mem(content).ok()?;
        let mut out = String::new();
        let mut chars = 0usize;
        for number in doc.get_pages().keys() {
            if let Ok(t) = doc.extract_text(&[*number]) {
                chars += t.chars().count();
                out.push_str(&t);
                out.push('\n');
                if chars >= MAX_TEXT {
                    break;
                }
            }
        }
        Some(out)
    }));
    let text = ws(&attempt.ok()??);
    (!text.is_empty()).then_some(text)
}

/// Text of a PDF as `(text, method)`; method is `"lopdf"`, `"stdlib"` (the built-in scan) or
/// `"none"`. With `use_lopdf == false` only the scan runs. Never panics.
pub fn pdf_text(content: &[u8], use_lopdf: bool) -> (String, &'static str) {
    let (_, scan_text, truncated) = info_and_text(content);
    finish_text(content, scan_text, truncated, use_lopdf)
}

pub(crate) fn finish_text(
    content: &[u8],
    scan_text: String,
    truncated: bool,
    use_lopdf: bool,
) -> (String, &'static str) {
    if use_lopdf && !truncated {
        if let Some(t) = lopdf_text(content) {
            return (t, "lopdf");
        }
    }
    if scan_text.is_empty() {
        (String::new(), "none")
    } else {
        (scan_text, "stdlib")
    }
}

#[cfg(test)]
pub(crate) fn pass_with(content: &[u8], lim: Limits, want_text: bool) -> (PdfInfo, String, bool) {
    let p = pass(content, lim, want_text);
    (p.info, p.text, p.truncated)
}
