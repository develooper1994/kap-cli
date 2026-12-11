//! Detect KAP site changes before they silently break the pipeline.
//!
//! [`contract_checks`] calls each endpoint the pipeline depends on with a known input and
//! verifies the shape of the answer. [`bundle_diff`] reads the site's JavaScript bundles and
//! compares the API paths found there with the known list in `api-reference.json` (built into
//! the binary), so new or removed endpoints show up early.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use jiff::civil::Date;
use jiff::ToSpan;
use regex::Regex;
use serde_json::{json, Value};

use kapetl_net::api::{self, DisclosureFilter, ExpectedFund};
use kapetl_net::{KapClient, KapError};
use kapetl_parse::{
    kap_datetime, parse_group_list, parse_sector_tree, parse_statement, StatementArchive,
};

pub const API_REFERENCE: &str = include_str!("../api-reference.json");

enum Fail {
    Kap(KapError),
    Changed(String),
}

impl From<KapError> for Fail {
    fn from(e: KapError) -> Self {
        Fail::Kap(e)
    }
}

type Check<'a> = Result<String, Fail>;

fn changed<T>(message: impl Into<String>) -> Result<T, Fail> {
    Err(Fail::Changed(message.into()))
}

fn need<'v>(rows: &'v Value, keys: &[&str], label: &str) -> Result<&'v Vec<Value>, Fail> {
    let Some(list) = rows.as_array().filter(|l| !l.is_empty()) else {
        return changed(format!("{label}: empty or not a list"));
    };
    let missing: Vec<&str> = keys
        .iter()
        .copied()
        .filter(|k| list[0].get(k).is_none())
        .collect();
    if !missing.is_empty() {
        return changed(format!("{label}: missing fields {missing:?}"));
    }
    Ok(list)
}

#[derive(Default)]
struct State {
    member: Option<String>,
    index: Option<i64>,
}

fn latest_period(today: Date) -> (i32, u32) {
    let (year, month) = (
        i32::from(today.year()),
        u32::from(today.month().unsigned_abs()),
    );
    if month > 3 {
        (year, (month - 1) / 3)
    } else {
        (year - 1, 4)
    }
}

/// Run every check; rows of `{check, status, detail}`. Status: ok, changed, error, blocked.
pub fn contract_checks(client: &KapClient, today: Date) -> Vec<Value> {
    let mut state = State::default();
    let names = [
        "company list",
        "disclosure list",
        "disclosure detail",
        "funds",
        "subjects",
        "statement items",
        "index lists",
        "sector tree",
        "financial archives",
        "statement parser",
        "expected filings",
        "corporate actions",
    ];
    let mut results = Vec::new();
    for name in names {
        let outcome: Check = match name {
            "company list" => (|| {
                let rows = api::company_items(client, "IGS", "A")?;
                let list = need(
                    &rows,
                    &[
                        "mkkMemberOid",
                        "kapMemberOid",
                        "kapMemberTitle",
                        "stockCode",
                        "payIslemDurumu",
                        "kapMemberType",
                        "kapMemberState",
                    ],
                    "company/items",
                )?;
                state.member = list
                    .iter()
                    .find(|r| r["stockCode"] == "ASELS")
                    .or(list.first())
                    .and_then(|r| r["mkkMemberOid"].as_str())
                    .map(str::to_string);
                Ok(format!("{} listed companies", list.len()))
            })(),
            "disclosure list" => (|| {
                let rows = api::disclosure_list(
                    client,
                    today - 3.days(),
                    today,
                    &DisclosureFilter::default(),
                )?;
                let list = need(&rows, &["disclosureBasic"], "disclosure/list/main")?;
                let basic = &list[0]["disclosureBasic"];
                for key in [
                    "disclosureIndex",
                    "publishDate",
                    "title",
                    "disclosureClass",
                    "mkkMemberOid",
                ] {
                    if basic.get(key).is_none() {
                        return changed(format!("disclosureBasic lacks {key}"));
                    }
                }
                let published = basic["publishDate"].as_str();
                if kap_datetime(published).as_deref() == published {
                    return changed(format!("unknown date format {published:?}"));
                }
                state.index = basic["disclosureIndex"].as_i64();
                Ok(format!("{} disclosures in 4 days", list.len()))
            })(),
            "disclosure detail" => (|| {
                let Some(index) = state.index else {
                    return changed("no disclosure index from the list check");
                };
                let detail = api::disclosure_detail(client, index)?;
                for key in ["disclosure", "disclosureBody", "attachments"] {
                    if detail.get(key).is_none() {
                        return changed(format!("attachment-detail lacks {key}"));
                    }
                }
                if kap_datetime(detail["disclosure"]["disclosureBasic"]["publishDate"].as_str())
                    .is_none()
                {
                    return changed("detail publishDate missing");
                }
                Ok("body and attachment list present".into())
            })(),
            "funds" => (|| {
                let rows = api::fund_criteria(client, "YF", "Y")?;
                let list = need(
                    &rows,
                    &["fundOid", "fundCode", "fundName", "mkkMemberOid"],
                    "fund/criteria",
                )?;
                Ok(format!("{} active mutual funds", list.len()))
            })(),
            "subjects" => (|| {
                let rows = api::disclosure_subjects(client, "ALL", true)?;
                need(
                    &rows,
                    &["subjectOid", "subject", "disclosureClass"],
                    "disclosure/subjects",
                )?;
                Ok("ok".into())
            })(),
            "statement items" => (|| {
                let rows = api::statement_items(client, "GENERAL")?;
                let list = need(
                    &rows,
                    &["itemId", "websiteLabel"],
                    "compare-items-by-sector",
                )?;
                Ok(format!("{} items", list.len()))
            })(),
            "index lists" => (|| {
                let (_, content) = api::group_list_export(client, "indices")?;
                let members = if content.starts_with(b"PK") {
                    parse_group_list(&content).unwrap_or_default()
                } else {
                    Vec::new()
                };
                if !members.iter().any(|m| m.0 == "BIST 30") {
                    return changed("indices list has no BIST 30 block");
                }
                Ok(format!("{} index memberships", members.len()))
            })(),
            "sector tree" => (|| {
                let pairs = parse_sector_tree(&api::sector_page(client)?);
                if pairs.is_empty() {
                    return changed("sectorTitles not found in the Sektorler page");
                }
                Ok(format!("{} sectors", pairs.len()))
            })(),
            "financial archives" => (|| {
                let (mut year, mut period) = latest_period(today);
                let member = state.member.clone().unwrap_or_default();
                for _ in 0..4 {
                    if api::financial_period_exists(client, year, period)? {
                        let rows = api::financial_report_list(client, &member, year, period)?;
                        let kind = if rows.is_array() { "list" } else { "other" };
                        return Ok(format!(
                            "market archive for {year}/{period} exists; company list {kind}"
                        ));
                    }
                    (year, period) = if period > 1 {
                        (year, period - 1)
                    } else {
                        (year - 1, 4)
                    };
                }
                changed("no market archive in the last four periods")
            })(),
            "statement parser" => (|| {
                let member = state.member.clone().unwrap_or_default();
                for year in [i32::from(today.year()) - 1, i32::from(today.year()) - 2] {
                    let file = tempfile::Builder::new()
                        .suffix(".zip")
                        .tempfile()
                        .map_err(|e| Fail::Changed(e.to_string()))?;
                    api::financial_report_archive(client, &member, year, 4, file.path())?;
                    let Ok(archive) = StatementArchive::open(file.path()) else {
                        continue;
                    };
                    if let Some(m) = archive.members().first() {
                        let content = archive.read(m).map_err(|e| Fail::Changed(e.to_string()))?;
                        let parsed = parse_statement(&content);
                        let kinds: BTreeSet<&str> =
                            parsed.rows.iter().map(|r| r.kind.as_str()).collect();
                        let labelled = parsed
                            .rows
                            .iter()
                            .flat_map(|r| &r.values)
                            .filter(|v| v.column_label.is_some())
                            .count();
                        if !kinds.contains("balance_sheet") || labelled == 0 {
                            return changed(format!(
                                "statement {}: kinds {kinds:?}, {labelled} labelled values",
                                m.index
                            ));
                        }
                        return Ok(format!(
                            "{} {}/{}: {} rows, kinds {kinds:?}",
                            m.code,
                            m.year,
                            m.period,
                            parsed.rows.len()
                        ));
                    }
                }
                changed("no statement XLS in the company archive")
            })(),
            "expected filings" => (|| {
                let rows = api::expected_fund(
                    client,
                    today,
                    today + 7.days(),
                    &ExpectedFund {
                        fund_types: &["YF"],
                        ..Default::default()
                    },
                )?;
                need(
                    &rows,
                    &["fundCode", "subject", "startDate", "endDate"],
                    "expected-disclosure-inquiry/fund",
                )?;
                Ok("ok".into())
            })(),
            _ => (|| {
                let rows = api::ca_calendar(
                    client,
                    i32::from(today.year()),
                    u32::from(today.month().unsigned_abs()),
                )?;
                let list = rows.as_array().cloned().unwrap_or_default();
                if list.first().is_some_and(|r| r.get("date").is_none()) {
                    return changed("ca/allCa rows lack date");
                }
                Ok(format!("{} days with events", list.len()))
            })(),
        };
        let (status, detail, stop) = match outcome {
            Ok(detail) => ("ok", detail, false),
            Err(Fail::Kap(e)) => (
                if e.blocked { "blocked" } else { "error" },
                e.message.clone(),
                e.blocked,
            ),
            Err(Fail::Changed(m)) => ("changed", m, false),
        };
        results.push(json!({"check": name, "status": status, "detail": detail}));
        if stop {
            break;
        }
    }
    results
}

static CHUNK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/_next/static/chunks/[A-Za-z0-9_.~-]+\.js").unwrap());
static API_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"["'`]/?(api/[A-Za-z0-9_\-]+(?:/[A-Za-z0-9_\-]+)*)"#).unwrap());
static LANG_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/(tr|en)/").unwrap());

fn known_paths() -> BTreeSet<String> {
    let entries: Vec<Value> = serde_json::from_str(API_REFERENCE).unwrap_or_default();
    entries
        .iter()
        .filter_map(|e| e["path"].as_str())
        .map(|p| LANG_PREFIX.replace(p, "").into_owned())
        .filter(|p| p.starts_with("api/"))
        .map(|p| {
            p.split('/')
                .take_while(|part| !part.contains('{'))
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect()
}

fn related(a: &str, b: &str) -> bool {
    a == b || a.starts_with(&format!("{b}/")) || b.starts_with(&format!("{a}/"))
}

/// API paths found in the site's scripts compared with `api-reference.json`.
pub fn bundle_diff(client: &KapClient) -> Value {
    let mut chunks = BTreeSet::new();
    for page in ["/tr", "/tr/Bildirim-Sorgu", "/tr/Sektorler"] {
        if let Ok(text) = client.get_text(page) {
            chunks.extend(CHUNK.find_iter(&text).map(|m| m.as_str().to_string()));
        }
    }
    let mut found = BTreeSet::new();
    for chunk in &chunks {
        if let Ok((_, content)) = client.get_bytes(chunk, None, "*/*") {
            let text = String::from_utf8_lossy(&content);
            found.extend(
                API_PATH
                    .captures_iter(&text)
                    .map(|c| c[1].to_string())
                    .filter(|p| p != "api"),
            );
        }
    }
    let known = known_paths();
    let new: Vec<&String> = found
        .iter()
        .filter(|p| !known.iter().any(|k| related(p, k)))
        .collect();
    let not_seen: Vec<&String> = known
        .iter()
        .filter(|k| !found.iter().any(|p| related(p, k)))
        .collect();
    json!({"scripts": chunks.len(), "found": found.len(), "new": new, "not_seen": not_seen})
}

/// True when [`bundle_diff`] found no API path that the known list lacks.
pub fn bundle_is_known(diff: &Value) -> bool {
    diff["new"].as_array().is_none_or(Vec::is_empty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_bundle_paths_fail_the_check() {
        assert!(bundle_is_known(&json!({"new": [], "not_seen": ["api/x"]})));
        assert!(!bundle_is_known(&json!({"new": ["api/y"]})));
    }

    #[test]
    fn reference_is_embedded_and_parsed() {
        let known = known_paths();
        assert!(known.len() > 20);
        assert!(known.contains("api/disclosure/list/main"));
        assert!(known.iter().all(|k| !k.contains('{')));
    }

    #[test]
    fn latest_period_rules() {
        assert_eq!(latest_period(jiff::civil::date(2026, 2, 1)), (2025, 4));
        assert_eq!(latest_period(jiff::civil::date(2026, 12, 5)), (2026, 3));
    }
}
