//! Turn what people type (codes, names, period words) into KAP identifiers (port of names.py).
//!
//! `ASELS`, `aselsan`, `BIST 30`, `yıllık` and `Toplam Varlıklar` all resolve against the
//! loaded reference tables. Ambiguous input raises [`NameError::Ambiguous`], listing candidates.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::pyval::py_str;
use crate::{Row, Store};

/// Errors of the name layer. `Message` mirrors Python's `KapError`, `Ambiguous` its subclass.
#[derive(Debug, thiserror::Error)]
pub enum NameError {
    /// Several candidates fit equally well; the text lists them.
    #[error("{0}")]
    Ambiguous(String),
    /// Nothing matched, nothing loaded, or the input is not understood.
    #[error("{0}")]
    Message(String),
    /// Database failure.
    #[error(transparent)]
    Db(#[from] anyhow::Error),
}

/// Result alias of this module.
pub type Result<T> = std::result::Result<T, NameError>;

fn msg<T>(text: String) -> Result<T> {
    Err(NameError::Message(text))
}

/// Lower case, Turkish aware, without diacritics or punctuation.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    let push = |c: char, out: &mut String, gap: &mut bool| {
        if c.is_ascii_digit() || c.is_ascii_lowercase() {
            if *gap && !out.is_empty() {
                out.push(' ');
            }
            *gap = false;
            out.push(c);
        } else {
            *gap = true;
        }
    };
    for ch in text.chars() {
        let ch = match ch {
            'İ' => 'i',
            'I' => 'ı',
            c => c,
        };
        for lower in ch.to_lowercase() {
            let c = match lower {
                'ç' => 'c',
                'ğ' => 'g',
                'ı' => 'i',
                'ö' => 'o',
                'ş' => 's',
                'ü' => 'u',
                'â' => 'a',
                'î' => 'i',
                'û' => 'u',
                c => c,
            };
            push(c, &mut out, &mut gap);
        }
    }
    out
}

static DROP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:a\s*s|t\s*a\s*s|anonim sirketi|sanayi|ve|ticaret|san|tic)\b").unwrap()
});

/// Fold, then remove corporate filler words.
fn loose_from_folded(folded: &str) -> String {
    DROP.replace_all(folded, " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn codes(stock_code: &str) -> Vec<String> {
    stock_code
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_uppercase())
        .collect()
}

/// A search term with its folded forms computed once.
struct Probe {
    upper: String,
    folded: String,
    loose: String,
    words: Vec<String>,
}

impl Probe {
    fn new(term: &str) -> Probe {
        let folded = fold(term);
        let loose = loose_from_folded(&folded);
        let source = if loose.is_empty() { &folded } else { &loose };
        let words = source
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect();
        Probe {
            upper: term.trim().to_uppercase(),
            folded,
            loose,
            words,
        }
    }

    /// 0 exact code, 1 exact name, 2 name starts with the words, 3 name starts with the text,
    /// 4 every word appears as a word, 5 every word appears.
    fn score(&self, code_list: &[String], name: &str) -> Option<i64> {
        if code_list.contains(&self.upper) {
            return Some(0);
        }
        if self.folded.is_empty() {
            return None;
        }
        let name_f = fold(name);
        let name_l = loose_from_folded(&name_f);
        if self.folded == name_f || (!self.loose.is_empty() && self.loose == name_l) {
            return Some(1);
        }
        for (probe, target) in [(&self.folded, &name_f), (&self.loose, &name_l)] {
            if !probe.is_empty()
                && target.len() >= probe.len()
                && target.starts_with(probe.as_str())
            {
                let rest = &target[probe.len()..];
                if rest.is_empty() || rest.starts_with(' ') {
                    return Some(2);
                }
            }
        }
        if name_f.starts_with(&self.folded)
            || (!self.loose.is_empty() && name_l.starts_with(&self.loose))
        {
            return Some(3);
        }
        let mut name_words: Vec<&str> = name_l.split(' ').collect();
        name_words.extend(name_f.split(' '));
        if self.words.iter().all(|w| name_words.contains(&w.as_str())) {
            return Some(4);
        }
        if self
            .words
            .iter()
            .all(|w| name_l.contains(w.as_str()) || name_f.contains(w.as_str()))
        {
            return Some(5);
        }
        None
    }
}

/// Lower score is a better match.
struct Candidate<R> {
    score: i64,
    key: String,
    row: R,
}

fn pick<R>(
    term: &str,
    mut candidates: Vec<Candidate<R>>,
    label: &str,
    describe: impl Fn(&R) -> String,
) -> Result<R> {
    if candidates.is_empty() {
        return msg(format!("No {label} matches '{term}'. Try `find {term}`."));
    }
    candidates.sort_by_key(|c| c.score); // stable, like Python's list.sort
    let best_score = candidates[0].score;
    let best: Vec<Candidate<R>> = candidates
        .into_iter()
        .filter(|c| c.score == best_score)
        .collect();
    let keys: HashSet<&str> = best.iter().map(|c| c.key.as_str()).collect();
    if keys.len() == 1 {
        return Ok(best.into_iter().next().unwrap().row);
    }
    // like Python's {key: candidate} dict: first position of a key, last candidate with that key
    let mut order: Vec<&str> = Vec::new();
    for c in &best {
        if !order.contains(&c.key.as_str()) {
            order.push(&c.key);
        }
    }
    let shown: Vec<String> = order
        .iter()
        .take(10)
        .map(|k| describe(&best.iter().rev().find(|c| c.key == *k).unwrap().row))
        .collect();
    let plural = match label {
        "company" => "companies".to_string(),
        "index" => "indices".to_string(),
        other => format!("{other}s"),
    };
    Err(NameError::Ambiguous(format!(
        "'{term}' matches several {plural}:\n  {}\nUse a code or a longer name.",
        shown.join("\n  ")
    )))
}

fn text<'a>(row: &'a Row, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or("")
}

fn shown(row: &Row, key: &str) -> String {
    row.get(key).map(py_str).unwrap_or_else(|| "None".into())
}

fn or_dash(row: &Row, key: &str) -> String {
    match row.get(key) {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => "-".into(),
    }
}

/// The companies row for a stock code, name fragment or mkkMemberOid (active, listed first).
pub fn company(store: &Store, term: &str) -> Result<Row> {
    company_with(store, term, true)
}

/// [`company`] with control over the active-first preference.
pub fn company_with(store: &Store, term: &str, active_first: bool) -> Result<Row> {
    let term = term.trim();
    if term.len() == 32 && term.chars().all(|c| c.is_ascii_hexdigit()) {
        let lower = term.to_lowercase();
        let rows = store.query(
            "SELECT * FROM companies WHERE mkk_member_oid = ?",
            &[&lower],
        )?;
        if let Some(row) = rows.into_iter().next() {
            return Ok(row);
        }
    }
    let rows = store.query(
        "SELECT mkk_member_oid, title, stock_code, member_type, state FROM companies",
        &[],
    )?;
    if rows.is_empty() {
        return msg("No companies are loaded. Run `reference` (or `build`) first.".into());
    }
    let probe = Probe::new(term);
    let mut candidates = Vec::new();
    for row in rows {
        if let Some(score) = probe.score(&codes(text(&row, "stock_code")), text(&row, "title")) {
            // prefer listed and active companies when the text fits several
            let rank = score * 4
                + if text(&row, "member_type") == "IGS" {
                    0
                } else {
                    1
                }
                + if text(&row, "state") == "A" || !active_first {
                    0
                } else {
                    2
                };
            candidates.push(Candidate {
                score: rank,
                key: text(&row, "mkk_member_oid").to_string(),
                row,
            });
        }
    }
    pick(term, candidates, "company", |r| {
        format!(
            "{:12} {} ({}/{})",
            or_dash(r, "stock_code"),
            shown(r, "title"),
            shown(r, "member_type"),
            shown(r, "state")
        )
    })
}

/// [`company`] for each term.
pub fn companies(store: &Store, terms: &[&str]) -> Result<Vec<Row>> {
    terms.iter().map(|t| company(store, t)).collect()
}

/// The funds row for a fund code or name fragment.
pub fn fund(store: &Store, term: &str) -> Result<Row> {
    let term = term.trim();
    let rows = store.query(
        "SELECT fund_oid, code, name, fund_type, state, founder_title FROM funds",
        &[],
    )?;
    if rows.is_empty() {
        return msg("No funds are loaded. Run `reference` (or `build`) first.".into());
    }
    let probe = Probe::new(term);
    let mut candidates = Vec::new();
    for row in rows {
        let code = text(&row, "code").to_uppercase();
        if let Some(score) = probe.score(&[code], text(&row, "name")) {
            let rank = score * 2 + if text(&row, "state") == "Y" { 0 } else { 1 };
            candidates.push(Candidate {
                score: rank,
                key: text(&row, "fund_oid").to_string(),
                row,
            });
        }
    }
    pick(term, candidates, "fund", |r| {
        format!(
            "{:6} {} ({}/{})",
            or_dash(r, "code"),
            shown(r, "name"),
            shown(r, "fund_type"),
            shown(r, "state")
        )
    })
}

/// Scheme names accepted by [`group_members`] mapped to their singular label.
pub const GROUP_SCHEMES: [(&str, &str); 3] = [
    ("index", "indices"),
    ("sector", "sectors"),
    ("market", "markets"),
];

fn scheme_label(scheme: &str) -> &str {
    if scheme == "indices" {
        "index"
    } else {
        scheme.strip_suffix('s').unwrap_or(scheme)
    }
}

/// Companies in an index, sector or market (`scheme` is `indices`, `sectors` or `markets`)
/// given by (part of) its name. Returns the matched group name and its resolvable members.
pub fn group_members(store: &Store, scheme: &str, term: &str) -> Result<(String, Vec<Row>)> {
    let names: Vec<String> = store
        .query(
            "SELECT DISTINCT group_name FROM company_groups WHERE scheme = ?",
            &[&scheme],
        )?
        .iter()
        .map(|r| text(r, "group_name").to_string())
        .collect();
    if names.is_empty() {
        return msg(format!(
            "No {scheme} lists are loaded. Run `reference` first."
        ));
    }
    let probe = Probe::new(term);
    let squashed_term = fold(term).replace(' ', "");
    let mut candidates = Vec::new();
    for name in names {
        let mut score = probe.score(&[], &name);
        if score.is_none() && squashed_term == fold(&name).replace(' ', "") {
            score = Some(1);
        }
        if let Some(score) = score {
            candidates.push(Candidate {
                score,
                key: name.clone(),
                row: name,
            });
        }
    }
    let group = pick(term, candidates, scheme_label(scheme), |s: &String| {
        s.clone()
    })?;
    let stock_codes: Vec<String> = store
        .query(
            "SELECT stock_code FROM company_groups WHERE scheme = ? AND group_name = ? ORDER BY position",
            &[&scheme, &group],
        )?
        .iter()
        .map(|r| text(r, "stock_code").to_string())
        .collect();
    let mut found = Vec::new();
    for code in stock_codes {
        match company(store, &code) {
            Ok(row) => found.push(row),
            Err(NameError::Db(e)) => return Err(NameError::Db(e)),
            Err(_) => {} // a fund or bond in the market list, or an unlisted code
        }
    }
    Ok((group, found))
}

/// Period number to words accepted after folding.
pub const PERIOD_WORDS: [(i64, &[&str]); 4] = [
    (
        1,
        &[
            "1",
            "3a",
            "3ay",
            "3aylik",
            "q1",
            "c1",
            "1c",
            "1ceyrek",
            "ilkceyrek",
            "ceyrek1",
        ],
    ),
    (
        2,
        &[
            "2",
            "6a",
            "6ay",
            "6aylik",
            "q2",
            "c2",
            "2c",
            "h1",
            "yariyil",
            "ilkyari",
            "altiaylik",
        ],
    ),
    (
        3,
        &["3", "9a", "9ay", "9aylik", "q3", "c3", "3c", "dokuzaylik"],
    ),
    (
        4,
        &[
            "4", "12a", "12ay", "12aylik", "q4", "c4", "4c", "yillik", "yil", "annual", "fy",
            "yilsonu",
        ],
    ),
];

/// Display labels of the four periods.
pub const PERIOD_LABELS: [(i64, &str); 4] = [
    (1, "3 aylık"),
    (2, "6 aylık"),
    (3, "9 aylık"),
    (4, "yıllık"),
];

/// Label of a period number.
pub fn period_label(period: i64) -> Option<&'static str> {
    PERIOD_LABELS
        .iter()
        .find(|(n, _)| *n == period)
        .map(|(_, l)| *l)
}

/// `"yıllık"`, `"6 aylık,yıllık"`, `"q1-q4"`, `"tümü"`, `"1-4"` to a sorted list of 1..=4.
pub fn periods(text: &str) -> Result<Vec<i64>> {
    if text.is_empty() {
        return Ok(vec![1, 2, 3, 4]);
    }
    let mut result = Vec::new();
    // like re.split("[,;]+"): runs of separators collapse, but the ends keep an empty part
    let raw: Vec<&str> = text.split([',', ';']).collect();
    let last = raw.len() - 1;
    for (i, part) in raw.into_iter().enumerate() {
        if part.is_empty() && i != 0 && i != last {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            let low = periods(a)?[0];
            let high = periods(b)?[0];
            result.extend(low..=high);
            continue;
        }
        let key = fold(part).replace(' ', "");
        if ["tumu", "hepsi", "all", "tum", ""].contains(&key.as_str()) {
            result.extend([1, 2, 3, 4]);
            continue;
        }
        match PERIOD_WORDS
            .iter()
            .find(|(_, words)| words.contains(&key.as_str()))
        {
            Some((n, _)) => result.push(*n),
            None => {
                return msg(format!(
                    "Unknown period '{part}'. Use 3 aylık, 6 aylık, 9 aylık or yıllık."
                ))
            }
        }
    }
    result.sort_unstable();
    result.dedup();
    Ok(result)
}

static SIMPLE_YEARS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\d,\s-]+$").unwrap());
static LAST_N: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:son|last)(\d+)$").unwrap());

/// Largest year [`years`] accepts (the last year of a calendar date).
pub const MAX_YEAR: i64 = 9999;

/// `"2025"`, `"2021-2025"`, `"son 3"` / `"last3"` to a list of years (`today` defaults to now).
pub fn years(text: &str, today: Option<jiff::civil::Date>) -> Result<Vec<i64>> {
    let mut text = text.trim().to_string();
    let current = i64::from(
        today
            .unwrap_or_else(|| jiff::ZonedDateTime::now().date())
            .year(),
    );
    if !SIMPLE_YEARS.is_match(&text) {
        text = fold(&text).replace(' ', "");
    }
    if let Some(m) = LAST_N.captures(&text) {
        let n: i64 = m[1]
            .parse()
            .ok()
            .filter(|n| (1..=current).contains(n))
            .ok_or_else(|| NameError::Message(format!("Bad year count in '{text}'.")))?;
        return Ok(((current - n + 1)..=current).collect());
    }
    // Years outside 1..=9999 are not dates; checking before a range is expanded also keeps
    // "1-99999999999" from building a list of billions of years.
    let parse = |s: &str| -> Result<i64> {
        s.parse()
            .ok()
            .filter(|y| (1..=MAX_YEAR).contains(y))
            .ok_or_else(|| {
                NameError::Message(format!(
                    "Bad year '{s}'. Give a year such as 2025, 2021-2025 or 'son 3'."
                ))
            })
    };
    let mut result = Vec::new();
    for part in text.replace(' ', "").split(',') {
        if let Some((low, high)) = part.split_once('-') {
            result.extend(parse(low)?..=parse(high)?);
        } else if !part.is_empty() {
            result.push(parse(part)?);
        }
    }
    if result.is_empty() {
        return msg("Give a year such as 2025, 2021-2025 or 'son 3'.".into());
    }
    Ok(result)
}

/// Disclosure class code to words accepted after folding.
pub const DISCLOSURE_CLASS_WORDS: [(&str, &[&str]); 5] = [
    ("FR", &["fr", "finansal", "finansal rapor", "financial"]),
    ("ODA", &["oda", "ozel durum", "ozel", "material event"]),
    (
        "DUY",
        &["duy", "duzenleyici", "duzenleyici kurum", "regulatory"],
    ),
    ("DG", &["dg", "diger", "other"]),
    ("CA", &["ca", "hak kullanimi", "hak", "corporate action"]),
];

/// `"özel durum"` to `"ODA"` etc.; empty input gives None.
pub fn disclosure_class(text: &str) -> Result<Option<&'static str>> {
    if text.is_empty() {
        return Ok(None);
    }
    let key = fold(text);
    for (code, words) in DISCLOSURE_CLASS_WORDS {
        if words.contains(&key.as_str()) {
            return Ok(Some(code));
        }
    }
    msg(format!(
        "Unknown disclosure class '{text}'. Use finansal rapor, özel durum, düzenleyici kurum, diğer or hak kullanımı."
    ))
}

/// Statement item ids from ids or labels (`"Toplam Varlıklar"`, `"hasılat"`).
pub fn items(store: &Store, terms: &[&str], sector: &str) -> Result<Vec<String>> {
    let rows = store.query(
        "SELECT item_id, label FROM statement_items WHERE sector = ?",
        &[&sector],
    )?;
    if rows.is_empty() {
        return msg("No statement items are loaded. Run `reference` first.".into());
    }
    let mut result = Vec::new();
    for term in terms {
        let probe = Probe::new(term);
        let mut candidates = Vec::new();
        for row in &rows {
            let id = text(row, "item_id");
            if *term == id {
                candidates.push(Candidate {
                    score: 0,
                    key: id.to_string(),
                    row: row.clone(),
                });
                continue;
            }
            if let Some(score) = probe.score(&[], text(row, "label")) {
                candidates.push(Candidate {
                    score,
                    key: id.to_string(),
                    row: row.clone(),
                });
            }
        }
        let row = pick(term, candidates, "statement item", |r| {
            format!("{} ({})", shown(r, "label"), shown(r, "item_id"))
        })?;
        result.push(text(&row, "item_id").to_string());
    }
    Ok(result)
}

/// One [`search_all`] result.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SearchHit {
    /// company, fund, index, sector, market or item.
    #[serde(rename = "type")]
    pub kind: String,
    pub code: Option<String>,
    pub name: Option<String>,
    pub detail: String,
}

fn opt(row: &Row, key: &str) -> Option<String> {
    row.get(key).and_then(Value::as_str).map(str::to_string)
}

/// Companies, funds, groups and items whose code or name fits `text`, best first.
pub fn search_all(store: &Store, text_in: &str, limit: usize) -> Result<Vec<SearchHit>> {
    let probe = Probe::new(text_in);
    let mut found: Vec<(i64, SearchHit)> = Vec::new();
    for row in store.query(
        "SELECT stock_code, title, member_type, state FROM companies",
        &[],
    )? {
        if let Some(score) = probe.score(&codes(text(&row, "stock_code")), text(&row, "title")) {
            found.push((
                score,
                SearchHit {
                    kind: "company".into(),
                    code: opt(&row, "stock_code"),
                    name: opt(&row, "title"),
                    detail: format!("{}/{}", shown(&row, "member_type"), shown(&row, "state")),
                },
            ));
        }
    }
    for row in store.query("SELECT code, name, fund_type, state FROM funds", &[])? {
        if let Some(score) = probe.score(&[text(&row, "code").to_uppercase()], text(&row, "name")) {
            found.push((
                score,
                SearchHit {
                    kind: "fund".into(),
                    code: opt(&row, "code"),
                    name: opt(&row, "name"),
                    detail: format!("{}/{}", shown(&row, "fund_type"), shown(&row, "state")),
                },
            ));
        }
    }
    for row in store.query(
        "SELECT scheme, group_name, COUNT(*) n FROM company_groups GROUP BY scheme, group_name",
        &[],
    )? {
        if let Some(score) = probe.score(&[], text(&row, "group_name")) {
            found.push((
                score,
                SearchHit {
                    kind: scheme_label(text(&row, "scheme")).to_string(),
                    code: None,
                    name: opt(&row, "group_name"),
                    detail: format!("{} members", shown(&row, "n")),
                },
            ));
        }
    }
    for row in store.query(
        "SELECT DISTINCT label, item_id, sector FROM statement_items",
        &[],
    )? {
        if let Some(score) = probe.score(&[], text(&row, "label")) {
            found.push((
                score + 1,
                SearchHit {
                    kind: "item".into(),
                    code: opt(&row, "item_id"),
                    name: opt(&row, "label"),
                    detail: shown(&row, "sector"),
                },
            ));
        }
    }
    found.sort_by(|a, b| {
        (a.0, &a.1.kind, a.1.name.as_deref().unwrap_or("")).cmp(&(
            b.0,
            &b.1.kind,
            b.1.name.as_deref().unwrap_or(""),
        ))
    });
    Ok(found.into_iter().take(limit).map(|f| f.1).collect())
}
