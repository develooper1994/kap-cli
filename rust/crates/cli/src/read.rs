//! Offline reading: the queries behind `status`, `company`, `financials`, `news`,
//! `calendar`, `search`, `sql` and `sources`. Shared by the CLI and the HTTP API.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, Context, Result};
use jiff::civil::Date;
use jiff::ToSpan;
use rusqlite::{OpenFlags, ToSql};
use serde_json::{json, Map, Value};

use kapetl_net::{api, KapClient};
use kapetl_store::{names, Store};

use crate::output::Row;

pub const BILDIRIM_URL: &str = "https://www.kap.org.tr/tr/Bildirim/";

const KINDS: [(&str, &str); 10] = [
    ("bilanco", "balance_sheet"),
    ("balance", "balance_sheet"),
    ("gelir", "income_statement"),
    ("income", "income_statement"),
    ("kapsamli", "comprehensive_income"),
    ("nakit", "cash_flow"),
    ("cash", "cash_flow"),
    ("ozkaynak", "equity_changes"),
    ("equity", "equity_changes"),
    ("nazim", "off_balance_sheet"),
];
pub const KIND_LABELS: [(&str, &str); 7] = [
    ("balance_sheet", "Bilanço"),
    ("income_statement", "Gelir tablosu"),
    ("comprehensive_income", "Kapsamlı gelir"),
    ("cash_flow", "Nakit akış"),
    ("equity_changes", "Özkaynak değişim"),
    ("off_balance_sheet", "Nazım hesaplar"),
    ("other", "Diğer"),
];

fn kind_label(kind: &str) -> &'static str {
    KIND_LABELS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or("Diğer", |(_, l)| l)
}

/// Split "a, b,,c" into ["a", "b", "c"].
pub fn list(text: Option<&str>) -> Vec<String> {
    text.unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn s(row: &Row, key: &str) -> String {
    match row.get(key) {
        Some(Value::String(v)) => v.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn period_text(value: Option<&Value>) -> String {
    match value.and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    }) {
        Some(p) => names::period_label(p).map_or(p.to_string(), str::to_string),
        None => String::new(),
    }
}

/// Companies picked with company names, index, sector, market and listing, or `None`.
#[derive(Debug, Default, Clone)]
pub struct Selection {
    pub company: Option<String>,
    pub index: Option<String>,
    pub sector: Option<String>,
    pub market: Option<String>,
    pub listing: Option<String>,
}

impl Selection {
    pub fn resolve(&self, store: &Store) -> Result<Option<Vec<Row>>> {
        let mut rows: Vec<Row> = Vec::new();
        if let Some(text) = &self.company {
            let terms = list(Some(text));
            let refs: Vec<&str> = terms.iter().map(String::as_str).collect();
            rows.extend(names::companies(store, &refs)?);
        }
        for (value, scheme) in [
            (&self.index, "indices"),
            (&self.sector, "sectors"),
            (&self.market, "markets"),
        ] {
            if let Some(value) = value {
                let (group, members) = names::group_members(store, scheme, value)?;
                if members.is_empty() {
                    bail!("{group} has no known companies.");
                }
                rows.extend(members);
            }
        }
        if let Some(listing) = &self.listing {
            let key = names::fold(listing).replace(' ', "");
            let wanted = match key.as_str() {
                "islemgormeyen" | "nottraded" | "gormeyen" | "unlisted" => "not_traded",
                "islemgoren" | "traded" | "goren" | "listed" => "traded",
                _ => bail!("--listing takes 'işlem gören' or 'işlem görmeyen'."),
            };
            let all = store.query(
                "SELECT mkk_member_oid, title, stock_code, member_type, state FROM v_companies WHERE listing = ?",
                &[&wanted])?;
            rows = if rows.is_empty() {
                all
            } else {
                let allowed: std::collections::HashSet<String> =
                    all.iter().map(|r| s(r, "mkk_member_oid")).collect();
                rows.into_iter()
                    .filter(|r| allowed.contains(&s(r, "mkk_member_oid")))
                    .collect()
            };
            if rows.is_empty() {
                bail!("No company matches that selection.");
            }
        }
        if rows.is_empty() {
            return Ok(None);
        }
        let mut seen = std::collections::HashSet::new();
        rows.retain(|r| seen.insert(s(r, "mkk_member_oid")));
        Ok(Some(rows))
    }
}

pub fn member_oids(rows: &Option<Vec<Row>>) -> Option<Vec<String>> {
    rows.as_ref()
        .map(|r| r.iter().map(|x| s(x, "mkk_member_oid")).collect())
}

pub fn status(store: &Store, path: &Path) -> Result<Value> {
    let state: Map<String, Value> = store
        .query(
            "SELECT key, value FROM etl_state WHERE key NOT LIKE 'statements.%' ORDER BY key",
            &[],
        )?
        .into_iter()
        .map(|r| (s(&r, "key"), r.get("value").cloned().unwrap_or(Value::Null)))
        .collect();
    let archives: Vec<String> = store
        .query(
            "SELECT key FROM etl_state WHERE key LIKE 'statements.bulk.%' ORDER BY key",
            &[],
        )?
        .iter()
        .map(|r| {
            s(r, "key")
                .splitn(3, '.')
                .nth(2)
                .unwrap_or_default()
                .replace('.', "/")
        })
        .collect();
    let counts: Map<String, Value> = store
        .counts()?
        .into_iter()
        .map(|(t, n)| (t.to_string(), json!(n)))
        .collect();
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    Ok(json!({
        "database": std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()),
        "size_mb": megabytes(size),
        "counts": counts,
        "state": state,
        "market_archives_loaded": archives,
        "statement_periods": store.query(
            "SELECT year, period, COUNT(*) AS companies FROM statements \
             GROUP BY year, period ORDER BY year DESC, period DESC LIMIT 12", &[])?,
        "recent_runs": store.query(
            "SELECT job, started_at, status, rows, requests, message FROM etl_runs ORDER BY run_id DESC LIMIT 10", &[])?,
    }))
}

pub fn company_summary(store: &Store, name: &str) -> Result<Row> {
    let row = names::company(store, name)?;
    let oid = s(&row, "mkk_member_oid");
    let full = store
        .query("SELECT * FROM companies WHERE mkk_member_oid = ?", &[&oid])?
        .into_iter()
        .next()
        .context("company row disappeared")?;
    let raw: Value = serde_json::from_str(&s(&full, "raw")).unwrap_or(Value::Null);
    let codes = list(Some(&s(&full, "stock_code")));
    let mut groups: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    if !codes.is_empty() {
        let sql = format!(
            "SELECT scheme, group_name FROM company_groups WHERE stock_code IN ({}) ORDER BY scheme, group_name",
            vec!["?"; codes.len()].join(","));
        let params: Vec<&dyn ToSql> = codes.iter().map(|c| c as &dyn ToSql).collect();
        for g in store.query(&sql, &params)? {
            groups
                .entry(s(&g, "scheme"))
                .or_default()
                .push(g.get("group_name").cloned().unwrap_or(Value::Null));
        }
    }
    let statements: Vec<String> = store
        .query(
            "SELECT year, period, consolidation FROM v_latest_statements WHERE mkk_member_oid = ? \
                ORDER BY year DESC, period DESC LIMIT 8",
            &[&oid],
        )?
        .iter()
        .map(|r| {
            let cons = s(r, "consolidation");
            format!(
                "{} {} ({})",
                s(r, "year"),
                period_text(r.get("period")),
                if cons.is_empty() { "-" } else { &cons }
            )
        })
        .collect();
    let loaded = store.query(
        "SELECT COUNT(*) AS n FROM disclosures WHERE mkk_member_oid = ?",
        &[&oid],
    )?;
    let latest = store.query(
        "SELECT publish_time || '  ' || title AS t FROM disclosures WHERE mkk_member_oid = ? \
         ORDER BY publish_time DESC LIMIT 1",
        &[&oid],
    )?;
    let summary = json!({
        "code": full.get("stock_code"), "name": full.get("title"), "type": full.get("member_type"),
        "active": s(&full, "state") == "A", "city": full.get("city"), "auditor": full.get("auditor"),
        "listing": store.query("SELECT listing FROM v_companies WHERE mkk_member_oid = ?", &[&oid])?
            .first().and_then(|r| r.get("listing").cloned()),
        "paid_capital": raw.get("paidCapital"),
        "indices": groups.remove("indices").unwrap_or_default(),
        "sectors": groups.remove("sectors").unwrap_or_default(),
        "markets": groups.remove("markets").unwrap_or_default(),
        "statements": statements,
        "disclosures_loaded": loaded.first().and_then(|r| r.get("n").cloned()),
        "latest_disclosure": latest.first().and_then(|r| r.get("t").cloned()),
    });
    Ok(summary.as_object().cloned().unwrap_or_default())
}

/// A company's statement lines, one row per line with one column per statement column.
/// Returns `(heading, rows)`; the heading names the filing, unit and link.
pub fn financials(
    store: &Store,
    name: &str,
    year: Option<&str>,
    period: Option<&str>,
    table: &str,
    all_rows: bool,
) -> Result<(String, Vec<Row>)> {
    let row = names::company(store, name)?;
    let oid = s(&row, "mkk_member_oid");
    let mut sql = String::from("SELECT * FROM v_latest_statements WHERE mkk_member_oid = ?");
    let mut params: Vec<Box<dyn ToSql>> = vec![Box::new(oid)];
    if let Some(y) = year {
        sql += " AND year = ?";
        params.push(Box::new(*names::years(y, None)?.last().context("no year")?));
    }
    if let Some(p) = period {
        sql += " AND period = ?";
        params.push(Box::new(*names::periods(p)?.last().context("no period")?));
    }
    sql += " ORDER BY year DESC, period DESC LIMIT 1";
    let refs: Vec<&dyn ToSql> = params.iter().map(|b| b.as_ref()).collect();
    let Some(statement) = store.query(&sql, &refs)?.into_iter().next() else {
        let code = s(&row, "stock_code");
        bail!(
            "No statements loaded for {code} {}. Run: statements --company {} --year {} --period yıllık",
            s(&row, "title"),
            code.split(',').next().unwrap_or(""),
            year.map_or_else(|| (i32::from(crate::pipeline::today().year()) - 1).to_string(), str::to_string)
        );
    };
    let folded = names::fold(table);
    let kinds: Vec<&str> = if ["tumu", "all", "hepsi"].contains(&folded.as_str()) {
        KIND_LABELS.iter().map(|(k, _)| *k).collect()
    } else {
        let mut kinds = Vec::new();
        for part in list(Some(table)) {
            let key = names::fold(&part);
            let kind = KINDS
                .iter()
                .find(|(k, _)| *k == key)
                .or_else(|| KINDS.iter().find(|(k, _)| k.starts_with(&key)))
                .map(|(_, v)| *v);
            match kind {
                Some(k) => kinds.push(k),
                None => bail!("Unknown table '{part}'. Use bilanço, gelir, kapsamlı, nakit, özkaynak or nazım."),
            }
        }
        kinds
    };
    let statement_id = statement
        .get("statement_id")
        .cloned()
        .unwrap_or(Value::Null)
        .as_i64()
        .unwrap_or(0);
    let sql = format!(
        "SELECT kind, row_order, label, footnote, column_label, value FROM statement_values \
         WHERE statement_id = ? AND kind IN ({}) ORDER BY kind, row_order, column_key",
        vec!["?"; kinds.len()].join(",")
    );
    let mut params: Vec<&dyn ToSql> = vec![&statement_id];
    params.extend(kinds.iter().map(|k| k as &dyn ToSql));
    let mut columns: Vec<String> = Vec::new();
    let mut lines: BTreeMap<(usize, i64), Row> = BTreeMap::new();
    for v in store.query(&sql, &params)? {
        let column = Some(s(&v, "column_label"))
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "?".into());
        if !columns.contains(&column) {
            columns.push(column.clone());
        }
        let kind = s(&v, "kind");
        let key = (
            kinds.iter().position(|k| *k == kind).unwrap_or(0),
            v.get("row_order").and_then(Value::as_i64).unwrap_or(0),
        );
        let line = lines.entry(key).or_insert_with(|| {
            let mut m = Row::new();
            m.insert("table".into(), json!(kind_label(&kind)));
            m.insert(
                "line".into(),
                v.get("label").cloned().unwrap_or(Value::Null),
            );
            m.insert(
                "note".into(),
                v.get("footnote").cloned().unwrap_or(Value::Null),
            );
            m
        });
        line.insert(column, v.get("value").cloned().unwrap_or(Value::Null));
    }
    let rows: Vec<Row> = lines
        .into_values()
        .filter(|line| {
            all_rows
                || columns
                    .iter()
                    .any(|c| line.get(c).is_some_and(|v| !v.is_null()))
        })
        .map(|line| {
            let mut out = Row::new();
            for key in ["table", "line", "note"]
                .iter()
                .map(|s| s.to_string())
                .chain(columns.iter().cloned())
            {
                out.insert(key.clone(), line.get(&key).cloned().unwrap_or(Value::Null));
            }
            out
        })
        .collect();
    let scale = statement.get("scale").and_then(Value::as_i64).unwrap_or(1);
    let heading = format!(
        "{}  {}  {} {}  {}  ({} x{})  {}{}",
        s(&row, "stock_code"),
        s(&row, "title"),
        s(&statement, "year"),
        period_text(statement.get("period")),
        s(&statement, "consolidation"),
        s(&statement, "currency"),
        scale,
        BILDIRIM_URL,
        s(&statement, "disclosure_index")
    );
    Ok((heading, rows))
}

pub fn news(
    store: &Store,
    name: Option<&str>,
    days: i64,
    class: Option<&str>,
    limit: i64,
    today: Date,
) -> Result<Vec<Row>> {
    let since = (today - days.days()).to_string();
    let mut sql = format!(
        "SELECT publish_time AS time, stock_code AS code, company_title AS company, title, summary, \
         '{BILDIRIM_URL}' || disclosure_index AS link FROM disclosures WHERE publish_time >= ?");
    let mut params: Vec<Box<dyn ToSql>> = vec![Box::new(since)];
    if let Some(name) = name {
        sql += " AND mkk_member_oid = ?";
        params.push(Box::new(s(&names::company(store, name)?, "mkk_member_oid")));
    }
    if let Some(cls) = class.map(names::disclosure_class).transpose()?.flatten() {
        sql += " AND disclosure_class = ?";
        params.push(Box::new(cls.to_string()));
    }
    sql += " ORDER BY publish_time DESC LIMIT ?";
    params.push(Box::new(limit));
    let refs: Vec<&dyn ToSql> = params.iter().map(|b| b.as_ref()).collect();
    store.query(&sql, &refs)
}

pub fn calendar(store: &Store, name: Option<&str>, days: i64, today: Date) -> Result<Vec<Row>> {
    let start = today.to_string();
    let until = (today + days.days()).to_string();
    let title = name
        .map(|n| names::company(store, n))
        .transpose()?
        .map(|r| s(&r, "title"));
    let mut params: Vec<&dyn ToSql> = vec![&start, &until];
    if let Some(t) = &title {
        params.push(t);
    }
    let filter = if title.is_some() {
        " AND title = ?"
    } else {
        ""
    };
    let mut rows = store.query(&format!(
        "SELECT substr(start_date, 1, 10) AS start, substr(end_date, 1, 10) AS end, code, title AS name, \
         subject AS what, rule_type AS term FROM expected_filings \
         WHERE end_date >= ? AND start_date <= ?{filter} ORDER BY end_date, title"), &params)?;
    let filter = if title.is_some() {
        " AND company_title = ?"
    } else {
        ""
    };
    rows.extend(store.query(&format!(
        "SELECT event_date AS start, NULL AS end, NULL AS code, company_title AS name, event_type AS what, \
         '{BILDIRIM_URL}' || disclosure_index AS term FROM ca_events \
         WHERE event_date BETWEEN ? AND ?{filter} ORDER BY event_date"), &params)?);
    rows.sort_by_key(|r| {
        let end = s(r, "end");
        if end.is_empty() {
            s(r, "start")
        } else {
            end
        }
    });
    Ok(rows)
}

pub fn search(store: &Store, text: &str, limit: i64) -> Result<Vec<Row>> {
    if !store.has_fts {
        bail!("This SQLite build has no FTS5.");
    }
    store.query(&format!(
        "SELECT d.publish_time AS time, d.stock_code AS code, d.company_title AS company, d.title, \
         snippet(disclosure_search, 2, '[', ']', '…', 12) AS excerpt, '{BILDIRIM_URL}' || d.disclosure_index AS link \
         FROM disclosure_search JOIN disclosures d ON d.disclosure_index = disclosure_search.rowid \
         WHERE disclosure_search MATCH ? ORDER BY rank LIMIT ?"), &[&text, &limit])
}

pub fn find(store: &Store, text: &str, limit: usize) -> Result<Vec<Row>> {
    Ok(names::search_all(store, text, limit)?
        .into_iter()
        .filter_map(|hit| serde_json::to_value(hit).ok()?.as_object().cloned())
        .collect())
}

pub fn sources(store: &Store) -> Result<Vec<Row>> {
    store.query("SELECT * FROM data_sources ORDER BY table_name", &[])
}

/// Run one SQL statement on a read-only connection.
pub fn sql_readonly(path: &Path, query: &str) -> Result<Vec<Row>> {
    if !path.exists() {
        bail!("{} does not exist.", path.display());
    }
    let conn = rusqlite::Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.execute_batch("PRAGMA query_only = ON")?;
    let mut stmt = conn
        .prepare(query)
        .map_err(|e| anyhow::anyhow!("SQL error: {e}"))?;
    let columns: Vec<String> = stmt.column_names().map(|c| c.to_string()).collect();
    let mut rows = stmt
        .query([])
        .map_err(|e| anyhow::anyhow!("SQL error: {e}"))?;
    let mut out = Vec::new();
    while let Some(r) = rows.next().map_err(|e| anyhow::anyhow!("SQL error: {e}"))? {
        let mut map = Row::new();
        for (i, name) in columns.iter().enumerate() {
            use rusqlite::types::ValueRef as V;
            map.insert(
                name.clone(),
                match r.get_ref(i)? {
                    V::Null => Value::Null,
                    V::Integer(n) => json!(n),
                    V::Real(f) => json!(f),
                    V::Text(t) => json!(String::from_utf8_lossy(t)),
                    V::Blob(b) => json!(b.iter().map(|x| format!("{x:02x}")).collect::<String>()),
                },
            );
        }
        out.push(map);
    }
    Ok(out)
}

/// The newest disclosures straight from KAP (`list/light`), without the database.
/// The rows are also stored when `store` is given and they have the list/main shape.
pub fn latest_live(client: &KapClient, store: Option<&Store>, limit: usize) -> Result<Vec<Row>> {
    let mut rows = match api::latest_disclosures(client)? {
        Value::Array(rows) => rows,
        _ => Vec::new(),
    };
    if rows.is_empty() {
        // list/light only covers today (empty on weekends and early mornings): fall back to
        // the last three days of the main list, one request
        let today = crate::pipeline::today();
        if let Value::Array(main) = api::disclosure_list(
            client,
            today - 3.days(),
            today,
            &api::DisclosureFilter::default(),
        )? {
            rows = main;
        }
        let time = |r: &Value| {
            kapetl_parse::kap_datetime(r["disclosureBasic"]["publishDate"].as_str())
                .unwrap_or_default()
        };
        rows.sort_by_cached_key(|r| std::cmp::Reverse(time(r)));
    }
    if let Some(store) = store {
        let shaped: Vec<Value> = rows
            .iter()
            .filter(|r| r.get("disclosureBasic").is_some())
            .cloned()
            .collect();
        if !shaped.is_empty() {
            store.upsert_disclosures(&shaped)?;
        }
    }
    let pick = |b: &Value, keys: &[&str]| {
        keys.iter()
            .find_map(|k| b.get(*k).filter(|v| !v.is_null()).cloned())
            .unwrap_or(Value::Null)
    };
    Ok(rows
        .iter()
        .take(limit)
        .map(|r| {
            let b = r.get("disclosureBasic").unwrap_or(r);
            let index = pick(b, &["disclosureIndex"]);
            let time = pick(b, &["publishDate"]);
            let mut out = Row::new();
            out.insert(
                "time".into(),
                time.as_str()
                    .and_then(|t| kapetl_parse::kap_datetime(Some(t)))
                    .map_or(time, Value::from),
            );
            out.insert("code".into(), pick(b, &["stockCode", "stockCodes"]));
            out.insert(
                "company".into(),
                pick(b, &["companyTitle", "companyName", "kapTitle"]),
            );
            out.insert("class".into(), pick(b, &["disclosureClass"]));
            out.insert("title".into(), pick(b, &["title", "subject"]));
            out.insert("summary".into(), pick(b, &["summary"]));
            out.insert(
                "link".into(),
                if index.is_null() {
                    Value::Null
                } else {
                    json!(format!("{BILDIRIM_URL}{index}"))
                },
            );
            out
        })
        .collect())
}

/// Size in MB with one decimal, for display.
#[expect(
    clippy::cast_precision_loss,
    reason = "a display value; f64 is exact below 2^53 bytes"
)]
fn megabytes(bytes: u64) -> f64 {
    (bytes as f64 / 1_048_576.0 * 10.0).round() / 10.0
}
