//! Dates, numbers, currency scale and entity decoding.

use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;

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
        0x80..=0x9f => out.push(CP1252[(n - 0x80) as usize]),
        0xd800..=0xdfff => out.push('\u{fffd}'),
        n if n > 0x10ffff => out.push('\u{fffd}'),
        0x1..=0x8 | 0xb | 0xe..=0x1f | 0x7f | 0xfdd0..=0xfdef => {}
        n if n & 0xfffe == 0xfffe => {}
        n => out.push(char::from_u32(n as u32).unwrap_or('\u{fffd}')),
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

// --- kap_datetime -----------------------------------------------------------------------

#[derive(Clone, Copy)]
enum P {
    Day,
    Month,
    Year,
    Hour,
    Min,
    Sec,
    Lit(u8),
    Space,
}
use P::*;

// Python's order: d.m.Y H:M:S, Y.m.d H:M:S, d-m-Y H:M:S, d.m.Y, d/m/Y H:M:S,
// Y-m-d H:M:S, Y-m-d, Y/m/d
const FORMATS: [&[P]; 8] = [
    &[
        Day,
        Lit(b'.'),
        Month,
        Lit(b'.'),
        Year,
        Space,
        Hour,
        Lit(b':'),
        Min,
        Lit(b':'),
        Sec,
    ],
    &[
        Year,
        Lit(b'.'),
        Month,
        Lit(b'.'),
        Day,
        Space,
        Hour,
        Lit(b':'),
        Min,
        Lit(b':'),
        Sec,
    ],
    &[
        Day,
        Lit(b'-'),
        Month,
        Lit(b'-'),
        Year,
        Space,
        Hour,
        Lit(b':'),
        Min,
        Lit(b':'),
        Sec,
    ],
    &[Day, Lit(b'.'), Month, Lit(b'.'), Year],
    &[
        Day,
        Lit(b'/'),
        Month,
        Lit(b'/'),
        Year,
        Space,
        Hour,
        Lit(b':'),
        Min,
        Lit(b':'),
        Sec,
    ],
    &[
        Year,
        Lit(b'-'),
        Month,
        Lit(b'-'),
        Day,
        Space,
        Hour,
        Lit(b':'),
        Min,
        Lit(b':'),
        Sec,
    ],
    &[Year, Lit(b'-'), Month, Lit(b'-'), Day],
    &[Year, Lit(b'/'), Month, Lit(b'/'), Day],
];

fn two(s: &[u8], pos: usize) -> Option<u32> {
    match (s.get(pos), s.get(pos + 1)) {
        (Some(a), Some(b)) if a.is_ascii_digit() && b.is_ascii_digit() => {
            Some(((a - b'0') * 10 + (b - b'0')) as u32)
        }
        _ => None,
    }
}

/// `out` = year, month, day, hour, minute, second.
fn num_field(
    tail: &[P],
    s: &[u8],
    pos: usize,
    out: &mut [u32; 6],
    slot: usize,
    candidates: &[(usize, u32, u32)],
) -> Option<usize> {
    for &(digits, lo, hi) in candidates {
        let value = if digits == 2 {
            two(s, pos)
        } else {
            s.get(pos)
                .filter(|b| b.is_ascii_digit())
                .map(|b| (b - b'0') as u32)
        };
        if let Some(v) = value {
            if v >= lo && v <= hi {
                out[slot] = v;
                if let Some(end) = match_fmt(tail, s, pos + digits, out) {
                    return Some(end);
                }
            }
        }
    }
    None
}

/// Mimics the regex Python's `strptime` builds, including its backtracking. Returns the end
/// position of the first successful match (not necessarily the whole string).
fn match_fmt(pat: &[P], s: &[u8], pos: usize, out: &mut [u32; 6]) -> Option<usize> {
    let Some((head, tail)) = pat.split_first() else {
        return Some(pos);
    };
    match head {
        Lit(c) => {
            if s.get(pos) == Some(c) {
                match_fmt(tail, s, pos + 1, out)
            } else {
                None
            }
        }
        Space => {
            let mut n = 0;
            while s.get(pos + n).is_some_and(|b| b.is_ascii_whitespace()) {
                n += 1;
            }
            (1..=n)
                .rev()
                .find_map(|take| match_fmt(tail, s, pos + take, out))
        }
        Year => {
            if (0..4).all(|i| s.get(pos + i).is_some_and(|b| b.is_ascii_digit())) {
                out[0] = (0..4).fold(0, |a, i| a * 10 + (s[pos + i] - b'0') as u32);
                match_fmt(tail, s, pos + 4, out)
            } else {
                None
            }
        }
        Month => num_field(tail, s, pos, out, 1, &[(2, 1, 12), (1, 1, 9)]),
        Day => {
            if let Some(end) = num_field(tail, s, pos, out, 2, &[(2, 1, 31), (1, 1, 9)]) {
                return Some(end);
            }
            // " [1-9]"
            if s.get(pos) == Some(&b' ')
                && s.get(pos + 1).is_some_and(|b| (b'1'..=b'9').contains(b))
            {
                out[2] = (s[pos + 1] - b'0') as u32;
                return match_fmt(tail, s, pos + 2, out);
            }
            None
        }
        Hour => num_field(tail, s, pos, out, 3, &[(2, 0, 23), (1, 0, 9)]),
        Min => num_field(tail, s, pos, out, 4, &[(2, 0, 59), (1, 0, 9)]),
        Sec => num_field(tail, s, pos, out, 5, &[(2, 0, 61), (1, 0, 9)]),
    }
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400) {
                29
            } else {
                28
            }
        }
    }
}

/// `'24.02.2026 18:27:36'`, `'24-02-2026 18:27:36'`, `'24.02.2026'`... to ISO
/// `"YYYY-MM-DD HH:MM:SS"`. Unparseable text is returned unchanged; `None`/empty gives `None`.
pub fn kap_datetime(text: Option<&str>) -> Option<String> {
    let text = text?;
    if text.is_empty() {
        return None;
    }
    let text = text.trim();
    let bytes = text.as_bytes();
    for fmt in FORMATS {
        let mut f = [0u32, 1, 1, 0, 0, 0]; // year, month, day, hour, minute, second
        if match_fmt(fmt, bytes, 0, &mut f) == Some(bytes.len()) {
            let [y, mo, d, h, mi, s] = f;
            if y >= 1 && d <= days_in_month(y, mo) && s <= 59 {
                return Some(format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}"));
            }
        }
    }
    Some(text.to_string())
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
    fn datetimes() {
        let k = |s| kap_datetime(Some(s));
        assert_eq!(
            k("04.12.2026 23:27:01").as_deref(),
            Some("2026-12-04 23:27:01")
        );
        assert_eq!(
            k("2026.12.04 23:27:01").as_deref(),
            Some("2026-12-04 23:27:01")
        );
        assert_eq!(k("02.12.2026").as_deref(), Some("2026-12-02 00:00:00"));
        assert_eq!(k("2026/12/02").as_deref(), Some("2026-12-02 00:00:00"));
        assert_eq!(k("4.1.2026 1:2:3").as_deref(), Some("2026-01-04 01:02:03"));
        assert_eq!(k("31.02.2026").as_deref(), Some("31.02.2026"));
        assert_eq!(kap_datetime(None), None);
        assert_eq!(k("garbage").as_deref(), Some("garbage"));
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
}
