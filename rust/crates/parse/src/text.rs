//! Dates, numbers, currency scale and entity decoding.

use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;

pub use kapetl_types::kap_datetime;

/// Python `html.unescape` (subset: all HTML5 names with `;`, numeric references, and the
/// legacy semicolon-less `amp lt gt quot nbsp copy reg`). Borrowed when nothing to decode.
pub(crate) fn unescape(s: &str) -> Cow<'_, str> {
    let Some(first) = memchr::memchr(b'&', s.as_bytes()) else {
        return Cow::Borrowed(s);
    };
    let mut out = String::with_capacity(s.len());
    out.push_str(&s[..first]);
    let mut rest = &s[first..];
    while let Some(pos) = memchr::memchr(b'&', rest.as_bytes()) {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..]; // starts with '&'
        let after = &rest[1..];
        if let Some(num) = after.strip_prefix('#') {
            let (hex, digits_src) = match num.strip_prefix(['x', 'X']) {
                Some(h) => (true, h),
                None => (false, num),
            };
            let len = digits_src
                .bytes()
                .take_while(|b| {
                    if hex {
                        b.is_ascii_hexdigit()
                    } else {
                        b.is_ascii_digit()
                    }
                })
                .count();
            if len == 0 {
                out.push('&');
                rest = after;
                continue;
            }
            let digits = &digits_src[..len];
            let mut consumed = 1 + 1 + (num.len() - digits_src.len()) + len;
            if rest[consumed..].starts_with(';') {
                consumed += 1;
            }
            let value = u64::from_str_radix(digits, if hex { 16 } else { 10 }).unwrap_or(u64::MAX);
            push_codepoint(&mut out, value);
            rest = &rest[consumed..];
            continue;
        }
        // named reference: [^\t\n\f <&#;]{1,32};?
        let mut len = 0;
        for (n, (i, c)) in after.char_indices().enumerate() {
            if n >= 32 || matches!(c, '\t' | '\n' | '\x0c' | ' ' | '<' | '&' | '#' | ';') {
                break;
            }
            len = i + c.len_utf8();
        }
        if len == 0 {
            out.push('&');
            rest = after;
            continue;
        }
        let name = &after[..len];
        if after[len..].starts_with(';') {
            let candidate = &rest[..len + 2];
            let decoded = html_escape::decode_html_entities(candidate);
            if decoded.as_ref() != candidate {
                out.push_str(&decoded);
                rest = &rest[len + 2..];
                continue;
            }
        }
        const LEGACY: [(&str, char); 7] = [
            ("amp", '&'),
            ("lt", '<'),
            ("gt", '>'),
            ("quot", '"'),
            ("nbsp", '\u{a0}'),
            ("copy", '©'),
            ("reg", '®'),
        ];
        let mut done = false;
        for (legacy, ch) in LEGACY {
            if name.starts_with(legacy) {
                out.push(ch);
                rest = &rest[1 + legacy.len()..];
                done = true;
                break;
            }
        }
        if !done {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn push_codepoint(out: &mut String, n: u64) {
    const CP1252: [char; 32] = [
        '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}',
        '\u{8f}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}',
        '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}',
        '\u{178}',
    ];
    match n {
        0 => out.push('\u{fffd}'),
        0x0d => out.push('\r'),
        0x80..=0x9f => out.push(
            CP1252
                .get(usize::try_from(n - 0x80).unwrap_or(0))
                .copied()
                .unwrap_or('\u{fffd}'),
        ),
        0xd800..=0xdfff => out.push('\u{fffd}'),
        n if n > 0x10ffff => out.push('\u{fffd}'),
        0x1..=0x8 | 0xb | 0xe..=0x1f | 0x7f | 0xfdd0..=0xfdef => {}
        n if n & 0xfffe == 0xfffe => {}
        n => out.push(
            u32::try_from(n)
                .ok()
                .and_then(char::from_u32)
                .unwrap_or('\u{fffd}'),
        ),
    }
}

/// `" ".join(unescape(s).split())`.
pub(crate) fn collapse_ws(s: &str) -> String {
    let s = unescape(s);
    let mut out = String::with_capacity(s.len());
    for word in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// Parse Turkish formatted numbers: `"29.086.476"`, `"(1.234)"`, `"-12,5"`.
/// Returns `None` for empty, `-`, `--` and unparseable text.
pub fn tr_number(text: &str) -> Option<f64> {
    let t = text.trim();
    let t: Cow<str> = if t.contains([' ', '\u{a0}']) {
        Cow::Owned(t.chars().filter(|&c| c != ' ' && c != '\u{a0}').collect())
    } else {
        Cow::Borrowed(t)
    };
    if t.is_empty() || t == "-" || t == "--" {
        return None;
    }
    let negative = t.starts_with('(') && t.ends_with(')');
    let t = t.trim_matches(|c| c == '(' || c == ')');
    let b = t.as_bytes();
    // regex `-?\d+(\.\d+)?` fullmatch
    let body = b.strip_prefix(b"-").unwrap_or(b);
    let int_len = body.iter().take_while(|c| c.is_ascii_digit()).count();
    let rest = &body[int_len..];
    let plain = int_len > 0
        && (rest.is_empty()
            || (rest[0] == b'.' && rest.len() > 1 && rest[1..].iter().all(|c| c.is_ascii_digit())));
    let value: f64 = if plain && !rest.is_empty() && rest.len() - 1 != 3 {
        t.parse().ok()?
    } else {
        t.replace('.', "").replace(',', ".").parse().ok()?
    };
    Some(if negative { -value } else { value })
}

static SCALE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*([\d.,]*)\s*([A-Za-zÇĞİÖŞÜçğıöşü$€]+)").unwrap());

/// `"1.000 TL"` -> `("TL", 1000)`; `"TL"` -> `("TL", 1)`; `"1000TL"` -> `("TL", 1000)`;
/// empty -> `(None, None)`; text without a currency -> `(trimmed text, None)`.
pub fn scale_of(text: &str) -> (Option<String>, Option<i64>) {
    if text.is_empty() {
        return (None, None);
    }
    match SCALE.captures(text) {
        None => (Some(text.trim().to_string()), None),
        Some(m) => {
            let digits: String = m[1].chars().filter(|c| *c != '.' && *c != ',').collect();
            let scale = if digits.is_empty() {
                1
            } else {
                digits.parse().unwrap_or(i64::MAX)
            };
            (Some(m[2].to_string()), Some(scale))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        let cases: [(&str, Option<f64>); 11] = [
            ("29.086.476", Some(29086476.0)),
            ("(1.234)", Some(-1234.0)),
            ("-12,5", Some(-12.5)),
            ("1.5", Some(1.5)),
            ("", None),
            ("-", None),
            ("1.234,5", Some(1234.5)),
            ("abc", None),
            ("12\u{a0}345,5", Some(12345.5)),
            ("-1.234", Some(-1234.0)),
            ("1.2345", Some(1.2345)),
        ];
        for (text, expected) in cases {
            assert_eq!(tr_number(text), expected, "{text}");
        }
    }

    #[test]
    fn scales() {
        assert_eq!(scale_of("1.000 TL"), (Some("TL".into()), Some(1000)));
        assert_eq!(scale_of("TL"), (Some("TL".into()), Some(1)));
        assert_eq!(scale_of("1000TL"), (Some("TL".into()), Some(1000)));
        assert_eq!(scale_of(""), (None, None));
        assert_eq!(scale_of("123"), (Some("123".into()), None));
    }

    #[test]
    fn unescapes() {
        assert_eq!(
            unescape("a &amp; b &lt;&#65;&#x42;&gt; &quot;x&quot; &Ccedil;"),
            "a & b <AB> \"x\" Ç"
        );
        assert_eq!(unescape("&amp"), "&");
        assert_eq!(
            unescape("AT&T & co &unknown; &#;"),
            "AT&T & co &unknown; &#;"
        );
        assert_eq!(unescape("&amp;lt;"), "&lt;");
    }

    // Expected values from Python's tr_number and html.unescape (kapetl 0.1).
    #[test]
    fn numbers_python_corners() {
        let cases: [(&str, Option<f64>); 7] = [
            ("(12", Some(12.0)),
            ("12)", Some(12.0)),
            ("1.234", Some(1234.0)),
            ("1,5", Some(1.5)),
            (" 29 086 476 ", Some(29086476.0)),
            ("12.", Some(12.0)),
            ("1.2.3", Some(123.0)),
        ];
        for (text, expected) in cases {
            assert_eq!(tr_number(text), expected, "{text}");
        }
    }

    #[test]
    fn numeric_references_python_corners() {
        let cases = [
            ("&#x110000;", "\u{fffd}"),
            ("&#xfffe;", ""),
            ("&#x1fffe;", ""),
            ("&#128;", "€"),
            ("&#159;", "Ÿ"),
            ("&#0;", "\u{fffd}"),
            ("&#55296;", "\u{fffd}"),
            ("&#65;x", "Ax"),
            ("&#x41;x", "Ax"),
            ("&#65", "A"),
            ("&#x41", "A"),
            ("a&#bad;", "a&#bad;"),
            ("&#13;", "\r"),
            ("&#7;", ""),
            ("&#xFDD0;", ""),
        ];
        for (text, expected) in cases {
            assert_eq!(unescape(text), expected, "{text}");
        }
    }
}
