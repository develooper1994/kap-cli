//! KAP date/time text to ISO, without a date library: a port of Python's `strptime` over the
//! formats KAP uses. Shared by the parser and the store.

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
            Some(u32::from((a - b'0') * 10 + (b - b'0')))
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
                .map(|b| u32::from(b - b'0'))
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
                out[0] = (0..4).fold(0, |a, i| a * 10 + u32::from(s[pos + i] - b'0'));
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
                out[2] = u32::from(s[pos + 1] - b'0');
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn whitespace_and_invalid_dates() {
        let k = |s| kap_datetime(Some(s));
        assert_eq!(k("  02.12.2026  ").as_deref(), Some("2026-12-02 00:00:00"));
        assert_eq!(k("29.02.2028").as_deref(), Some("2028-02-29 00:00:00"));
        assert_eq!(k("29.02.2027").as_deref(), Some("29.02.2027"));
        assert_eq!(
            k("2026-12-02 7:05:09").as_deref(),
            Some("2026-12-02 07:05:09")
        );
        assert_eq!(k("").as_deref(), None);
    }

    #[test]
    fn python_strptime_corners() {
        let k = |s| kap_datetime(Some(s));
        // several spaces between date and time (`\s+`)
        assert_eq!(
            k("04.12.2026   23:27:01").as_deref(),
            Some("2026-12-04 23:27:01")
        );
        // %d also matches a space and one digit
        assert_eq!(
            k("2026.12. 4 10:00:00").as_deref(),
            Some("2026-12-04 10:00:00")
        );
        // out-of-range fields leave the text as it is
        for bad in [
            "00.12.2026",
            "01.13.2026",
            "01.00.2026",
            "04.12.2026 24:00:00",
            "2026.12. 0 10:00:00",
        ] {
            assert_eq!(k(bad).as_deref(), Some(bad));
        }
        // month lengths
        assert_eq!(k("31.01.2026").as_deref(), Some("2026-01-31 00:00:00"));
        assert_eq!(k("30.04.2026").as_deref(), Some("2026-04-30 00:00:00"));
        assert_eq!(k("31.04.2026").as_deref(), Some("31.04.2026"));
        assert_eq!(k("31.12.2026").as_deref(), Some("2026-12-31 00:00:00"));
    }
}
