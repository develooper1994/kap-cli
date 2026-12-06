//! Turkish-aware text helpers (own copies of `names.fold`, `parse.tr_number` and friends).

/// Python's `str.isspace` set: Unicode White_Space plus the ASCII separators 0x1c-0x1f.
#[inline]
pub(crate) fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Equivalent of Python's `str.split()` with no arguments.
pub(crate) fn split_ws(s: &str) -> impl Iterator<Item = &str> {
    s.split(is_py_space).filter(|p| !p.is_empty())
}

/// Equivalent of Python's `str.splitlines()` (without keepends).
pub(crate) fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut iter = s.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        let sep = matches!(
            c,
            '\n' | '\r'
                | '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if sep {
            out.push(&s[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' {
                if let Some(&(_, '\n')) = iter.peek() {
                    iter.next();
                    end += 1;
                }
            }
            start = end;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// Collapse whitespace inside lines and drop empty lines.
pub(crate) fn ws(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in splitlines(text) {
        let mut first = true;
        let before = out.len();
        if !out.is_empty() {
            out.push('\n');
        }
        let mark = out.len();
        for word in split_ws(line) {
            if !first {
                out.push(' ');
            }
            out.push_str(word);
            first = false;
        }
        if out.len() == mark {
            out.truncate(before);
        }
    }
    out
}

/// Turkish aware lower casing of `İ`/`I` (as `documents._low`).
pub(crate) fn low(text: &str) -> String {
    text.replace('İ', "i").replace('I', "ı").to_lowercase()
}

/// Lower case, Turkish aware, without diacritics or punctuation (`names.fold`).
pub fn fold(text: &str) -> String {
    let lowered = low(text);
    let mut out = String::with_capacity(lowered.len());
    let mut pending_space = false;
    for c in lowered.chars() {
        let mapped = match c {
            'ç' => 'c',
            'ğ' => 'g',
            'ı' => 'i',
            'ö' => 'o',
            'ş' => 's',
            'ü' => 'u',
            'â' => 'a',
            'î' => 'i',
            'û' => 'u',
            other => other,
        };
        if mapped.is_ascii_digit() || mapped.is_ascii_lowercase() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(mapped);
        } else {
            pending_space = true;
        }
    }
    out
}

/// Parse Turkish formatted numbers: `29.086.476`, `(1.234)`, `-12,5` (`parse.tr_number`).
pub fn tr_number(text: &str) -> Option<f64> {
    let cleaned: String = text
        .trim_matches(is_py_space)
        .chars()
        .filter(|&c| c != '\u{a0}' && c != ' ')
        .collect();
    if cleaned.is_empty() || cleaned == "-" || cleaned == "--" {
        return None;
    }
    let negative = cleaned.starts_with('(') && cleaned.ends_with(')');
    let body = cleaned.trim_matches(|c| c == '(' || c == ')');
    let value = if plain_decimal(body) {
        body.parse::<f64>().ok()?
    } else {
        body.replace('.', "")
            .replace(',', ".")
            .parse::<f64>()
            .ok()?
    };
    Some(if negative { -value } else { value })
}

/// `-?\d+(\.\d+)?` with exactly one dot whose fraction is not three digits long.
fn plain_decimal(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let mut parts = s.split('.');
    let (Some(int), Some(frac), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !int.is_empty()
        && int.bytes().all(|b| b.is_ascii_digit())
        && !frac.is_empty()
        && frac.bytes().all(|b| b.is_ascii_digit())
        && frac.len() != 3
}

/// Decode Windows-1254 the way Python's `cp1254` does; the seven undefined bytes are
/// dropped (`drop_undefined`) or become U+FFFD.
pub(crate) fn cp1254(bytes: &[u8], drop_undefined: bool) -> String {
    const UNDEFINED: [u8; 7] = [0x81, 0x8d, 0x8e, 0x8f, 0x90, 0x9d, 0x9e];
    if bytes.is_ascii() {
        // SAFETY-free fast path: ASCII is valid UTF-8.
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut out = String::with_capacity(bytes.len() + 8);
    let mut run_start = 0;
    let flush = |out: &mut String, run: &[u8]| {
        if !run.is_empty() {
            let (s, _) = encoding_rs::WINDOWS_1254.decode_without_bom_handling(run);
            out.push_str(&s);
        }
    };
    for (i, b) in bytes.iter().enumerate() {
        if UNDEFINED.contains(b) {
            flush(&mut out, &bytes[run_start..i]);
            if !drop_undefined {
                out.push('\u{fffd}');
            }
            run_start = i + 1;
        }
    }
    flush(&mut out, &bytes[run_start..]);
    out
}

/// Python `utf-8-sig` first, then `cp1254` with replacement characters.
pub(crate) fn decode_text(content: &[u8]) -> String {
    let body = content.strip_prefix(b"\xef\xbb\xbf").unwrap_or(content);
    match std::str::from_utf8(body) {
        Ok(s) => s.to_owned(),
        Err(_) => cp1254(content, false),
    }
}

/// First `n` characters of `s`.
pub(crate) fn take_chars(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}
