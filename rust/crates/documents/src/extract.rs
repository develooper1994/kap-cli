//! Field extractors for a few well-known report types.

use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

use crate::text::{fold, is_py_space, low, splitlines, tr_number};

/// Fields found in a report plus a confidence label (`high`, `medium` or `low`).
#[derive(Debug, Clone, PartialEq)]
pub struct Extracted {
    /// Field name to value.
    pub fields: Value,
    /// `high`, `medium` or `low`.
    pub confidence: &'static str,
}

/// Extractor function signature.
pub type Extractor = fn(&str) -> Extracted;

/// Extractor registered for a report type key, if any.
pub fn extractor_for(report_type: &str) -> Option<Extractor> {
    Some(match report_type {
        "audit_report" => extract_audit,
        "dividend" => extract_dividend,
        "portfolio_distribution" => extract_portfolio,
        "general_assembly" => extract_assembly,
        _ => return None,
    })
}

const MONTHS: [(&str, u32); 12] = [
    ("ocak", 1),
    ("subat", 2),
    ("mart", 3),
    ("nisan", 4),
    ("mayis", 5),
    ("haziran", 6),
    ("temmuz", 7),
    ("agustos", 8),
    ("eylul", 9),
    ("ekim", 10),
    ("kasim", 11),
    ("aralik", 12),
];

static DATE_NUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{1,2})\s*[./-]\s*(\d{1,2})\s*[./-]\s*(\d{4})").unwrap());
static DATE_TXT: LazyLock<Regex> = LazyLock::new(|| {
    let months: Vec<&str> = MONTHS.iter().map(|m| m.0).collect();
    Regex::new(&format!(
        r"(\d{{1,2}})\s+({})\s+(\d{{4}})",
        months.join("|")
    ))
    .unwrap()
});
static MONEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(br[uü]t|net)\b[^\d]{0,60}?(\d[\d.]*(?:,\d+)?)").unwrap());
static PAY_DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:ödeme|dağıtım|odeme|dagitim)\s+tarihi[^\d]{0,30}(\d.{0,25})").unwrap()
});
static PERCENT_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<item>.*?[^\W\d_].*?)\s+(?:%\s*(?P<a>\d[\d.,]*)|(?P<b>\d[\d.,]*)\s*%)$")
        .unwrap()
});
static MEETING_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:toplantı|toplanti)\s+tarihi\s*:?\s*(.{0,40})").unwrap());

fn number(token: &str) -> Option<f64> {
    tr_number(token.trim_end_matches(['.', ',']))
}

fn valid_date(year: i32, month: u32, day: u32) -> bool {
    if year < 1 || !(1..=12).contains(&month) || day < 1 {
        return false;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    day <= days
}

/// Matches of `re` that are not glued to a digit on either side (emulates `(?<!\d)...(?!\d)`).
fn standalone<'t>(re: &Regex, text: &'t str) -> Vec<regex::Captures<'t>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos <= text.len() {
        let Some(caps) = re.captures_at(text, pos) else {
            break;
        };
        let whole = caps.get(0).unwrap();
        let before_digit = text[..whole.start()]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_digit());
        let after_digit = text[whole.end()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit());
        if before_digit || after_digit {
            pos = whole.start()
                + text[whole.start()..]
                    .chars()
                    .next()
                    .map_or(1, char::len_utf8);
            continue;
        }
        pos = whole.end().max(whole.start() + 1);
        out.push(caps);
    }
    out
}

/// Earliest `dd.mm.yyyy` or `15 Mart 2024` date in `text` as ISO text.
pub fn iso_date(text: &str) -> Option<String> {
    let folded = fold(text);
    let lowered = low(text);
    let mut found: Vec<(usize, i32, u32, u32)> = Vec::new();
    for c in standalone(&DATE_NUM, &lowered) {
        let start = lowered[..c.get(0).unwrap().start()].chars().count();
        let (d, m, y) = (c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?);
        found.push((start, y, m, d));
    }
    for c in standalone(&DATE_TXT, &folded) {
        let at = folded.find(c.get(0).unwrap().as_str()).unwrap_or(0);
        let month = MONTHS.iter().find(|m| m.0 == &c[2]).map_or(0, |m| m.1);
        found.push((at, c[3].parse().ok()?, month, c[1].parse().ok()?));
    }
    found.sort();
    found
        .into_iter()
        .find(|&(_, y, m, d)| valid_date(y, m, d))
        .map(|(_, y, m, d)| format!("{y:04}-{m:02}-{d:02}"))
}

/// Audit opinion and going-concern note.
pub fn extract_audit(text: &str) -> Extracted {
    let folded = format!(" {} ", fold(text)).replace("unqualified", "unmodified");
    const OPINIONS: [(&str, &[&str]); 4] = [
        (
            "gorus_bildirmekten_kacinma",
            &["gorus bildirmekten kacinma", "disclaimer of opinion"],
        ),
        ("olumsuz", &["olumsuz gorus", "adverse opinion"]),
        (
            "sartli",
            &["sartli gorus", "kosullu gorus", "qualified opinion"],
        ),
        (
            "olumlu",
            &["olumlu gorus", "unmodified opinion", "present fairly"],
        ),
    ];
    let opinion = OPINIONS
        .iter()
        .find(|(_, words)| words.iter().any(|w| folded.contains(w)))
        .map(|o| o.0);
    let going = folded.contains("isletmenin surekliligi") || folded.contains("going concern");
    Extracted {
        fields: json!({"opinion": opinion, "going_concern_note": going}),
        confidence: if opinion.is_some() { "high" } else { "low" },
    }
}

/// Per-share and total dividend amounts and the payment date.
pub fn extract_dividend(text: &str) -> Extracted {
    let lowered = low(text);
    let mut fields = Map::new();
    for c in MONEY.captures_iter(&lowered) {
        let Some(value) = number(&c[2]) else { continue };
        let start = c.get(0).unwrap().start();
        let tail: String = {
            let mut chars: Vec<char> = lowered[..start].chars().rev().take(50).collect();
            chars.reverse();
            chars.into_iter().collect()
        };
        let before = tail.rsplit('\n').next().unwrap_or("");
        let net = &c[1] == "net";
        let name = match (before.contains("toplam"), net) {
            (true, false) => "total_gross",
            (true, true) => "total_net",
            (false, false) => "gross_per_share",
            (false, true) => "net_per_share",
        };
        fields.entry(name).or_insert(json!(value));
    }
    if let Some(c) = PAY_DATE.captures(&lowered) {
        if let Some(date) = iso_date(&c[1]) {
            fields.insert("payment_date".into(), json!(date));
        }
    }
    let confidence =
        if fields.contains_key("gross_per_share") && fields.contains_key("net_per_share") {
            "high"
        } else if fields.is_empty() {
            "low"
        } else {
            "medium"
        };
    Extracted {
        fields: Value::Object(fields),
        confidence,
    }
}

/// Asset class / percentage lines of a portfolio distribution report.
pub fn extract_portfolio(text: &str) -> Extracted {
    let mut items = Vec::new();
    for line in splitlines(text) {
        let Some(c) = PERCENT_LINE.captures(line.trim_matches(is_py_space)) else {
            continue;
        };
        let token = c
            .name("a")
            .or_else(|| c.name("b"))
            .map_or("", |m| m.as_str());
        let Some(percent) = number(token) else {
            continue;
        };
        if (0.0..=100.0).contains(&percent) {
            let item = c["item"].trim_matches(|ch| ch == ' ' || ch == ':' || ch == '-');
            items.push(json!({"item": item, "percent": percent}));
        }
    }
    let confidence = match items.len() {
        0 => "low",
        1 | 2 => "medium",
        _ => "high",
    };
    Extracted {
        fields: json!({ "items": items }),
        confidence,
    }
}

/// Meeting date and type (`olagan` / `olaganustu`) of a general assembly document.
pub fn extract_assembly(text: &str) -> Extracted {
    let folded = fold(text);
    let kind = if folded.contains("olaganustu") {
        Some("olaganustu")
    } else if folded.contains("olagan") {
        Some("olagan")
    } else {
        None
    };
    let lowered = low(text);
    let date = MEETING_DATE
        .captures(&lowered)
        .and_then(|c| iso_date(&c[1]))
        .or_else(|| iso_date(text));
    let mut fields = Map::new();
    if let Some(d) = date {
        fields.insert("meeting_date".into(), json!(d));
    }
    if let Some(k) = kind {
        fields.insert("meeting_type".into(), json!(k));
    }
    let confidence = match fields.len() {
        2 => "high",
        0 => "low",
        _ => "medium",
    };
    Extracted {
        fields: Value::Object(fields),
        confidence,
    }
}
