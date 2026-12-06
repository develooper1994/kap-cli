//! One function per public KAP endpoint. See `api-reference.json` / `API.md` for evidence.
//!
//! Every function takes a [`KapClient`] first. JSON endpoints return the decoded JSON as
//! [`serde_json::Value`] (callers map fields); file endpoints return `(content_type, bytes)`.
//! Dates are [`chrono::NaiveDate`]: the disclosure list uses `DD.MM.YYYY`, `byCriteria`
//! and expected-filing endpoints use ISO `YYYY-MM-DD`.

use std::collections::VecDeque;
use std::path::Path;

use chrono::{Duration, NaiveDate};
use serde_json::{json, Map, Value};

use crate::client::{segment, KapClient, KapError};
use crate::java::unwrap_java_bytes;

pub const MEMBER_TYPES: [&str; 7] = ["IGS", "YK", "PYS", "BDK", "DK", "DCS", "KVH"];
pub const FUND_TYPES: [&str; 10] = [
    "BYF", "YF", "EYF", "OKS", "YYF", "VFF", "KFF", "GMF", "GSF", "PFF",
];
pub const DISCLOSURE_CLASSES: [&str; 5] = ["FR", "ODA", "DUY", "DG", "CA"];
pub const STATEMENT_SECTORS: [&str; 3] = ["GENERAL", "FINANCE", "INSURANCE"];
/// Reporting periods: 1 = 3 months, 2 = 6 months, 3 = 9 months, 4 = yearly.
pub const PERIODS: [(u32, &str); 4] = [
    (1, "3 aylık"),
    (2, "6 aylık"),
    (3, "9 aylık"),
    (4, "yıllık"),
];
/// Company profile document groups with their Turkish titles; `None` = unconfirmed
/// (the profile page uses these codes but ASELSAN had no rows).
pub const COMPANY_DOC_GROUPS: [(&str, Option<&str>); 7] = [
    ("FAR", Some("Faaliyet raporları")),
    ("KYUR", Some("Kurumsal yönetim uyum raporları")),
    ("SUR", Some("Sürdürülebilirlik raporları")),
    ("DEG", None),
    ("KDP", None),
    ("SYI", None),
    ("UNV", None),
];
pub const FUND_DOC_GROUPS: [&str; 7] = [
    "OTHERDUY",
    "YFBFDE",
    "YFBFDEG",
    "YFBFFIS",
    "YFBFPUE",
    "YFBFRODEG",
    "YFBFROE",
];
pub const GROUP_LISTS: [&str; 3] = ["indices", "sectors", "markets"];
/// `disclosure/list/main` rejects longer ranges with HTTP 500.
pub const MAX_LIST_DAYS: i64 = 91;
/// `members/byCriteria` and `funds/byCriteria` stop at this many rows.
pub const BY_CRITERIA_CAP: usize = 2000;

fn dmy(day: NaiveDate) -> String {
    day.format("%d.%m.%Y").to_string()
}

fn iso(day: NaiveDate) -> String {
    day.format("%Y-%m-%d").to_string()
}

fn strings(values: &[&str]) -> Value {
    Value::Array(
        values
            .iter()
            .map(|s| Value::String((*s).to_owned()))
            .collect(),
    )
}

/// Last day of a reporting period (1..=4 = March, June, September, December).
/// `None` for an invalid period or year.
pub fn period_end(year: i32, period: u32) -> Option<NaiveDate> {
    if !(1..=4).contains(&period) {
        return None;
    }
    let month = 3 * period;
    let following = NaiveDate::from_ymd_opt(year + i32::from(month == 12), month % 12 + 1, 1)?;
    following.pred_opt()
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

// Lookup ----------------------------------------------------------------------

/// `api/member/filter/{query}`.
pub fn member_search(client: &KapClient, query: &str) -> Result<Value, KapError> {
    client.get_json(&format!("api/member/filter/{}", segment(query)), None)
}

/// Search scope for [`search`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    Combined,
    Market,
    Smart,
}

impl SearchScope {
    pub fn as_str(self) -> &'static str {
        match self {
            SearchScope::Combined => "combined",
            SearchScope::Market => "market",
            SearchScope::Smart => "smart",
        }
    }
}

/// `api/search/{scope}` (POST).
pub fn search(
    client: &KapClient,
    keyword: &str,
    scope: SearchScope,
    disclosure_class: &str,
) -> Result<Value, KapError> {
    let body = json!({"keyword": keyword, "discClass": disclosure_class,
                      "lang": client.lang().as_str(), "channel": "WEB"});
    client.get_json(&format!("api/search/{}", scope.as_str()), Some(&body))
}

/// `api/company/items/{member_type}/{state}`; defaults in Python: `IGS`, `A`.
pub fn company_items(
    client: &KapClient,
    member_type: &str,
    state: &str,
) -> Result<Value, KapError> {
    client.get_json(&format!("api/company/items/{member_type}/{state}"), None)
}

/// `api/fund/founder/{fund_type}`.
pub fn fund_founders(client: &KapClient, fund_type: &str) -> Result<Value, KapError> {
    client.get_json(&format!("api/fund/founder/{fund_type}"), None)
}

/// `api/fund/criteria/{fund_type}/{state}`; state `Y` active, `T` liquidated.
pub fn fund_criteria(client: &KapClient, fund_type: &str, state: &str) -> Result<Value, KapError> {
    client.get_json(&format!("api/fund/criteria/{fund_type}/{state}"), None)
}

/// `api/params/{key}`.
pub fn params(client: &KapClient, key: &str) -> Result<Value, KapError> {
    client.get_json(&format!("api/params/{}", segment(key)), None)
}

/// `api/disclosure/subjects/{class}/{Y|N}`; Python defaults: `ALL`, company = true.
pub fn disclosure_subjects(
    client: &KapClient,
    disclosure_class: &str,
    company: bool,
) -> Result<Value, KapError> {
    let flag = if company { "Y" } else { "N" };
    client.get_json(
        &format!("api/disclosure/subjects/{disclosure_class}/{flag}"),
        None,
    )
}

/// `api/analysis/companies-by-sector/{sector}`; Python default `GENERAL`.
pub fn companies_by_sector(client: &KapClient, sector: &str) -> Result<Value, KapError> {
    client.get_json(&format!("api/analysis/companies-by-sector/{sector}"), None)
}

/// `api/analysis/funds-by-sector/{fund_type}`.
pub fn funds_by_sector(client: &KapClient, fund_type: &str) -> Result<Value, KapError> {
    client.get_json(&format!("api/analysis/funds-by-sector/{fund_type}"), None)
}

/// `api/analysis/compare-items-by-sector/{sector}`; Python default `GENERAL`.
pub fn statement_items(client: &KapClient, sector: &str) -> Result<Value, KapError> {
    client.get_json(
        &format!("api/analysis/compare-items-by-sector/{sector}"),
        None,
    )
}

/// `api/member/logo/{oid}` -> `(content_type, bytes)`.
pub fn member_logo(client: &KapClient, member_oid: &str) -> Result<(String, Vec<u8>), KapError> {
    client.get_bytes(
        &format!("api/member/logo/{}", segment(member_oid)),
        None,
        "*/*",
    )
}

// Disclosures -----------------------------------------------------------------

/// Filters for [`disclosure_list`] / [`disclosure_list_range`].
#[derive(Debug, Clone)]
pub struct DisclosureFilter<'a> {
    /// Restrict to one member (`mkkMemberOid`).
    pub member_oid: Option<&'a str>,
    /// Restrict to disclosure types.
    pub disclosure_types: Option<&'a [&'a str]>,
    /// Member types; default `["IGS", "DDK"]`. Ignored when `fund_types` is set.
    pub member_types: &'a [&'a str],
    /// Fund types; when non-empty the body carries `fundTypes` instead of `memberTypes`.
    pub fund_types: Option<&'a [&'a str]>,
}

impl Default for DisclosureFilter<'_> {
    fn default() -> Self {
        DisclosureFilter {
            member_oid: None,
            disclosure_types: None,
            member_types: &["IGS", "DDK"],
            fund_types: None,
        }
    }
}

/// Home-page list (`api/disclosure/list/main`). `start`/`end` must be at most 91 days
/// apart (inclusive); a longer range is rejected without a request.
pub fn disclosure_list(
    client: &KapClient,
    start: NaiveDate,
    end: NaiveDate,
    filter: &DisclosureFilter<'_>,
) -> Result<Value, KapError> {
    if (end - start).num_days() + 1 > MAX_LIST_DAYS {
        return Err(KapError::new(format!(
            "disclosure_list accepts at most {MAX_LIST_DAYS} days."
        )));
    }
    let mut body = Map::new();
    body.insert("fromDate".into(), dmy(start).into());
    body.insert("toDate".into(), dmy(end).into());
    body.insert(
        "disclosureTypes".into(),
        match filter.disclosure_types {
            Some(t) if !t.is_empty() => strings(t),
            _ => Value::Null,
        },
    );
    body.insert(
        "mkkMemberOid".into(),
        filter.member_oid.map_or(Value::Null, Value::from),
    );
    match filter.fund_types {
        Some(f) if !f.is_empty() => body.insert("fundTypes".into(), strings(f)),
        _ => body.insert("memberTypes".into(), strings(filter.member_types)),
    };
    client.get_json("api/disclosure/list/main", Some(&Value::Object(body)))
}

/// Rows of [`disclosure_list`] over any range, fetched 91 days at a time (lazily).
/// The iterator yields `Err` once and then stops.
pub fn disclosure_list_range<'a>(
    client: &'a KapClient,
    start: NaiveDate,
    end: NaiveDate,
    filter: &'a DisclosureFilter<'a>,
) -> impl Iterator<Item = Result<Value, KapError>> + 'a {
    let mut cursor = Some(start);
    let mut buffer: VecDeque<Value> = VecDeque::new();
    let mut failed = false;
    std::iter::from_fn(move || loop {
        if let Some(row) = buffer.pop_front() {
            return Some(Ok(row));
        }
        if failed {
            return None;
        }
        let from = cursor.filter(|c| *c <= end)?;
        let stop = end.min(from + Duration::days(MAX_LIST_DAYS - 1));
        cursor = stop.succ_opt();
        match disclosure_list(client, from, stop, filter) {
            Ok(Value::Array(rows)) => buffer.extend(rows),
            Ok(_) => {}
            Err(e) => {
                failed = true;
                return Some(Err(e));
            }
        }
    })
}

/// `api/disclosure/list/light`: the latest disclosures.
pub fn latest_disclosures(client: &KapClient) -> Result<Value, KapError> {
    client.get_json("api/disclosure/list/light", None)
}

/// Extra criteria for [`disclosures_by_criteria`].
#[derive(Debug, Clone)]
pub struct CompanyCriteria<'a> {
    pub member_type: &'a str,
    pub member_oids: &'a [&'a str],
    pub disclosure_class: &'a str,
    pub subject_oids: &'a [&'a str],
    /// Fields overriding/adding to the body (Python's `**extra`).
    pub extra: Map<String, Value>,
}

impl Default for CompanyCriteria<'_> {
    fn default() -> Self {
        CompanyCriteria {
            member_type: "IGS",
            member_oids: &[],
            disclosure_class: "",
            subject_oids: &[],
            extra: Map::new(),
        }
    }
}

/// `api/disclosure/members/byCriteria` (capped at [`BY_CRITERIA_CAP`] rows).
pub fn disclosures_by_criteria(
    client: &KapClient,
    start: NaiveDate,
    end: NaiveDate,
    c: &CompanyCriteria<'_>,
) -> Result<Value, KapError> {
    let mut body = json!({
        "fromDate": iso(start), "toDate": iso(end), "memberType": c.member_type,
        "mkkMemberOidList": c.member_oids, "inactiveMkkMemberOidList": [],
        "disclosureClass": c.disclosure_class, "subjectList": c.subject_oids,
        "isLate": "", "mainSector": "", "sector": "", "subSector": "", "marketOid": "",
        "index": "", "bdkReview": "", "bdkMemberOidList": [], "year": "", "term": "",
        "ruleType": "", "period": "", "fromSrc": false, "srcCategory": "",
        "disclosureIndexList": []});
    if let Value::Object(map) = &mut body {
        for (k, v) in &c.extra {
            map.insert(k.clone(), v.clone());
        }
    }
    client.get_json("api/disclosure/members/byCriteria", Some(&body))
}

/// Criteria for [`fund_disclosures_by_criteria`].
#[derive(Debug, Clone)]
pub struct FundCriteria<'a> {
    pub fund_types: &'a [&'a str],
    pub founder_oids: &'a [&'a str],
    pub fund_oids: &'a [&'a str],
    pub disclosure_class: &'a str,
    pub subject_oids: &'a [&'a str],
}

impl Default for FundCriteria<'_> {
    fn default() -> Self {
        FundCriteria {
            fund_types: &["BYF"],
            founder_oids: &[],
            fund_oids: &[],
            disclosure_class: "",
            subject_oids: &[],
        }
    }
}

/// `api/disclosure/funds/byCriteria` (capped at [`BY_CRITERIA_CAP`] rows).
pub fn fund_disclosures_by_criteria(
    client: &KapClient,
    start: NaiveDate,
    end: NaiveDate,
    c: &FundCriteria<'_>,
) -> Result<Value, KapError> {
    let body = json!({
        "fromDate": iso(start), "toDate": iso(end), "fundTypeList": c.fund_types,
        "mkkMemberOidList": c.founder_oids, "fundOidList": c.fund_oids,
        "passiveFundOidList": [], "disclosureClass": c.disclosure_class, "isLate": "",
        "subjectList": c.subject_oids, "discIndex": [], "fromSrc": false, "srcCategory": ""});
    client.get_json("api/disclosure/funds/byCriteria", Some(&body))
}

/// `api/notification/attachment-detail/{index}`: the first (only) row, or an error when empty.
pub fn disclosure_detail(client: &KapClient, disclosure_index: i64) -> Result<Value, KapError> {
    let rows = client.get_json(
        &format!("api/notification/attachment-detail/{disclosure_index}"),
        None,
    )?;
    match rows {
        Value::Array(mut a) if !a.is_empty() => Ok(a.swap_remove(0)),
        _ => Err(KapError::new(format!(
            "Disclosure {disclosure_index} was not found."
        ))),
    }
}

fn refuse_text(content_type: &str) -> Result<(), KapError> {
    if content_type == "text/html" || content_type == "application/json" {
        return Err(KapError::new(format!(
            "KAP returned {content_type} instead of a file."
        )));
    }
    Ok(())
}

/// `api/file/download/{obj_id}`: attachment bytes with the Java `byte[]` wrapper removed.
/// HTML and JSON responses are refused.
pub fn attachment(client: &KapClient, obj_id: &str) -> Result<(String, Vec<u8>), KapError> {
    let (content_type, mut content) = client.get_bytes(
        &format!("api/file/download/{}", segment(obj_id)),
        None,
        "*/*",
    )?;
    refuse_text(&content_type)?;
    let payload = unwrap_java_bytes(&content)?;
    let skip = content.len() - payload.len();
    if skip > 0 {
        content.drain(..skip);
    }
    Ok((content_type, content))
}

/// Like [`attachment`] but writes to `destination`, which must not exist yet
/// (Python's `"xb"`). Returns `(content_type, bytes_written)`.
pub fn attachment_to_file(
    client: &KapClient,
    obj_id: &str,
    destination: &Path,
) -> Result<(String, u64), KapError> {
    let (content_type, content) = attachment(client, obj_id)?;
    let io_err = |e: std::io::Error| {
        KapError::new(format!(
            "Could not save attachment to {}: {e}",
            destination.display()
        ))
    };
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(io_err)?;
    std::io::Write::write_all(&mut file, &content).map_err(io_err)?;
    Ok((content_type, content.len() as u64))
}

/// `api/BildirimPdf/{index}`.
pub fn disclosure_pdf(
    client: &KapClient,
    disclosure_index: i64,
) -> Result<(String, Vec<u8>), KapError> {
    client.get_bytes(&format!("api/BildirimPdf/{disclosure_index}"), None, "*/*")
}

/// `api/notification/export/{fmt}/{i1-i2-...}`; `fmt` is `excel` in Python's default.
pub fn disclosure_export(
    client: &KapClient,
    disclosure_indexes: &[i64],
    fmt: &str,
) -> Result<(String, Vec<u8>), KapError> {
    let joined = disclosure_indexes
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join("-");
    client.get_bytes(
        &format!("api/notification/export/{fmt}/{joined}"),
        None,
        "*/*",
    )
}

fn yearly_archive_path(member_oid: &str, year: i32) -> String {
    format!("api/batch-news/file-by-year/{}/{year}", segment(member_oid))
}

/// Yearly news archive as bytes.
pub fn yearly_news_archive(
    client: &KapClient,
    member_oid: &str,
    year: i32,
) -> Result<(String, Vec<u8>), KapError> {
    client.get_bytes(&yearly_archive_path(member_oid, year), None, "*/*")
}

/// Yearly news archive streamed to `destination`; returns the byte count.
pub fn yearly_news_archive_to_file(
    client: &KapClient,
    member_oid: &str,
    year: i32,
    destination: &Path,
) -> Result<u64, KapError> {
    client.download(&yearly_archive_path(member_oid, year), destination, None)
}

/// Profile document groups: see [`COMPANY_DOC_GROUPS`] (company `mkkMemberOid`)
/// and [`FUND_DOC_GROUPS`] (fund `objId`).
pub fn company_document_disclosures(
    client: &KapClient,
    group: &str,
    member_oid: &str,
) -> Result<Value, KapError> {
    client.get_json(
        &format!(
            "api/company-detail/disclosures/{group}/{}",
            segment(member_oid)
        ),
        None,
    )
}

/// `api/disclosure/filter/FILTERYFBF/{fund}/{subject}/{range}`; `date_range`: 0 today,
/// 1 yesterday, 30, 365 (Python default), or a year such as 2025.
pub fn fund_disclosures_by_subject(
    client: &KapClient,
    fund_oid: &str,
    subject_oid: &str,
    date_range: i32,
) -> Result<Value, KapError> {
    client.get_json(
        &format!(
            "api/disclosure/filter/FILTERYFBF/{}/{}/{date_range}",
            segment(fund_oid),
            segment(subject_oid)
        ),
        None,
    )
}

// Expected filings ------------------------------------------------------------

/// Criteria for [`expected_company`].
#[derive(Debug, Clone)]
pub struct ExpectedCompany<'a> {
    pub member_types: &'a [&'a str],
    pub member_oids: &'a [&'a str],
    pub disclosure_class: &'a str,
    pub subject_oids: &'a [&'a str],
}

impl Default for ExpectedCompany<'_> {
    fn default() -> Self {
        ExpectedCompany {
            member_types: &["IGS"],
            member_oids: &[],
            disclosure_class: "",
            subject_oids: &[],
        }
    }
}

/// `api/expected-disclosure-inquiry/company`.
pub fn expected_company(
    client: &KapClient,
    start: NaiveDate,
    end: NaiveDate,
    c: &ExpectedCompany<'_>,
) -> Result<Value, KapError> {
    let body = json!({
        "startDate": iso(start), "endDate": iso(end), "memberTypes": c.member_types,
        "mkkMemberOidList": c.member_oids, "disclosureClass": c.disclosure_class,
        "subjects": c.subject_oids, "mainSector": "", "sector": "", "subSector": "",
        "market": "", "index": "", "year": "", "term": "", "ruleType": ""});
    client.get_json("api/expected-disclosure-inquiry/company", Some(&body))
}

/// Criteria for [`expected_fund`].
#[derive(Debug, Clone)]
pub struct ExpectedFund<'a> {
    pub fund_types: &'a [&'a str],
    pub founder_oids: &'a [&'a str],
    pub fund_oids: &'a [&'a str],
    pub disclosure_class: &'a str,
    pub subject_oids: &'a [&'a str],
}

impl Default for ExpectedFund<'_> {
    fn default() -> Self {
        ExpectedFund {
            fund_types: &["BYF"],
            founder_oids: &[],
            fund_oids: &[],
            disclosure_class: "",
            subject_oids: &[],
        }
    }
}

/// `api/expected-disclosure-inquiry/fund`.
pub fn expected_fund(
    client: &KapClient,
    start: NaiveDate,
    end: NaiveDate,
    c: &ExpectedFund<'_>,
) -> Result<Value, KapError> {
    let body = json!({
        "startDate": iso(start), "endDate": iso(end), "fundTypes": c.fund_types,
        "mkkMemberOidList": c.founder_oids, "fundOidList": c.fund_oids,
        "disclosureClass": c.disclosure_class, "subjects": c.subject_oids});
    client.get_json("api/expected-disclosure-inquiry/fund", Some(&body))
}

// Financial statements --------------------------------------------------------

/// `api/financialTable/listCompanyExcelMembers/{oid}/{year}/{period}`.
pub fn financial_report_list(
    client: &KapClient,
    member_oid: &str,
    year: i32,
    period: u32,
) -> Result<Value, KapError> {
    client.get_json(
        &format!(
            "api/financialTable/listCompanyExcelMembers/{}/{year}/{period}",
            segment(member_oid)
        ),
        None,
    )
}

/// `api/home-financial/download-file/{oid}/{year}/{period}` streamed to `destination`.
pub fn financial_report_archive(
    client: &KapClient,
    member_oid: &str,
    year: i32,
    period: u32,
    destination: &Path,
) -> Result<u64, KapError> {
    client.download(
        &format!(
            "api/home-financial/download-file/{}/{year}/{period}",
            segment(member_oid)
        ),
        destination,
        None,
    )
}

/// `api/financialTable/checkFileExist/{year}/{period}`.
pub fn financial_period_exists(
    client: &KapClient,
    year: i32,
    period: u32,
) -> Result<bool, KapError> {
    let v = client.get_json(
        &format!("api/financialTable/checkFileExist/{year}/{period}"),
        None,
    )?;
    Ok(truthy(&v))
}

/// All companies' statements for one period as a ZIP (tens of MB), streamed to `destination`.
pub fn financial_period_archive(
    client: &KapClient,
    year: i32,
    period: u32,
    destination: &Path,
) -> Result<u64, KapError> {
    client.download(
        &format!("api/financialTable/download/{year}/{period}"),
        destination,
        None,
    )
}

/// Statement-item comparison export (`api/export/compareItems`, POST). `members` are
/// `(mkkMemberOid, title)` pairs; `company_type` is `IGS` by default. Returns XLSX bytes
/// (the `PK` signature is checked).
pub fn statement_item_export(
    client: &KapClient,
    members: &[(&str, &str)],
    years: &[i32],
    periods: &[u32],
    item_ids: &[&str],
    sector: &str,
    company_type: &str,
) -> Result<Vec<u8>, KapError> {
    let body = json!({
        "companyType": company_type,
        "mkkMemberIdList": members.iter().map(|m| m.0).collect::<Vec<_>>(),
        "mkkMemberTitleList": members.iter().map(|m| m.1).collect::<Vec<_>>(),
        "yearList": years.iter().map(i32::to_string).collect::<Vec<_>>(),
        "periodList": periods.iter().map(u32::to_string).collect::<Vec<_>>(),
        "itemIdList": item_ids, "sectors": [sector]});
    let (_, content) = client.get_bytes("api/export/compareItems", Some(&body), "*/*")?;
    if !content.starts_with(b"PK") {
        return Err(KapError::new("compareItems did not return an XLSX file."));
    }
    Ok(content)
}

// Corporate actions -----------------------------------------------------------

/// `api/ca/allCa/{year}/{MM}`.
pub fn ca_calendar(client: &KapClient, year: i32, month: u32) -> Result<Value, KapError> {
    client.get_json(&format!("api/ca/allCa/{year}/{month:02}"), None)
}

/// `api/ca/filteredCa/{year}/{MM}/{oid}`.
pub fn ca_calendar_company(
    client: &KapClient,
    year: i32,
    month: u32,
    member_oid: &str,
) -> Result<Value, KapError> {
    client.get_json(
        &format!(
            "api/ca/filteredCa/{year}/{month:02}/{}",
            segment(member_oid)
        ),
        None,
    )
}

// Company profile -------------------------------------------------------------

/// `api/company-detail/get-history/{oid}/{key}/{source}`; source `N` current KAP records
/// (Python default), `Y` old KAP records.
pub fn company_item_history(
    client: &KapClient,
    member_oid: &str,
    item_key: &str,
    source: &str,
) -> Result<Value, KapError> {
    client.get_json(
        &format!(
            "api/company-detail/get-history/{}/{}/{source}",
            segment(member_oid),
            segment(item_key)
        ),
        None,
    )
}

/// `api/cgif/get-history/{oid}/{table}/{item}`.
pub fn governance_item_history(
    client: &KapClient,
    member_oid: &str,
    table_key: &str,
    item_id: &str,
) -> Result<Value, KapError> {
    client.get_json(
        &format!(
            "api/cgif/get-history/{}/{}/{}",
            segment(member_oid),
            segment(table_key),
            segment(item_id)
        ),
        None,
    )
}

/// `api/cgif/get-history/cgif-table/{oid}/{table}/{flag}`; flag defaults to `N`.
pub fn governance_table_history(
    client: &KapClient,
    member_oid: &str,
    table_key: &str,
    flag: &str,
) -> Result<Value, KapError> {
    client.get_json(
        &format!(
            "api/cgif/get-history/cgif-table/{}/{}/{flag}",
            segment(member_oid),
            segment(table_key)
        ),
        None,
    )
}

/// `api/sustainability/get-history/{oid}/{table}/{item}`.
pub fn sustainability_item_history(
    client: &KapClient,
    member_oid: &str,
    table_key: &str,
    item_id: &str,
) -> Result<Value, KapError> {
    client.get_json(
        &format!(
            "api/sustainability/get-history/{}/{}/{}",
            segment(member_oid),
            segment(table_key),
            segment(item_id)
        ),
        None,
    )
}

/// Server-rendered profile HTML: `sirket-bilgileri/genel`, `cgif`, `kfif`, `sustainability`,
/// `sirket-finansal-bilgileri`, `fon-bilgileri/genel`, ... (`page` and `perma_link` are
/// used as given, like Python).
pub fn profile_page(client: &KapClient, page: &str, perma_link: &str) -> Result<String, KapError> {
    client.get_text(&format!("{page}/{perma_link}"))
}

/// Server-rendered full-text search results (disclosures and attachments); `page` starts at 1.
pub fn full_text_search_page(
    client: &KapClient,
    keyword: &str,
    page: u32,
) -> Result<String, KapError> {
    client.get_text(&format!("search/{}/{page}", segment(keyword)))
}

// Lists -----------------------------------------------------------------------

/// `api/company/generic/{fmt}/{member_type}/{state}`; Python defaults `IGS`, `A`, `excel`.
pub fn company_list_export(
    client: &KapClient,
    member_type: &str,
    state: &str,
    fmt: &str,
) -> Result<(String, Vec<u8>), KapError> {
    client.get_bytes(
        &format!("api/company/generic/{fmt}/{member_type}/{state}"),
        None,
        "*/*",
    )
}

/// Membership lists as XLSX: `kind` is one of [`GROUP_LISTS`].
pub fn group_list_export(client: &KapClient, kind: &str) -> Result<(String, Vec<u8>), KapError> {
    if !GROUP_LISTS.contains(&kind) {
        return Err(KapError::new(format!(
            "kind must be one of {GROUP_LISTS:?}"
        )));
    }
    client.get_bytes(&format!("api/company/{kind}/excel"), None, "*/*")
}

/// Sectors page HTML; holds the main sector / sub-sector tree.
pub fn sector_page(client: &KapClient) -> Result<String, KapError> {
    client.get_text("Sektorler")
}

/// `api/fund/generic/{fmt}/{fund_type}/{state}`; Python defaults `BYF`, `Y`, `excel`.
pub fn fund_list_export(
    client: &KapClient,
    fund_type: &str,
    state: &str,
    fmt: &str,
) -> Result<(String, Vec<u8>), KapError> {
    client.get_bytes(
        &format!("api/fund/generic/{fmt}/{fund_type}/{state}"),
        None,
        "*/*",
    )
}
