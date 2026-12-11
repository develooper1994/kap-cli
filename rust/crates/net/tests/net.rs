use std::sync::Arc;
use std::time::Duration;

use jiff::civil::Date;
use kapetl_net::api::{self, *};
use kapetl_net::mock::{MockOutcome, MockTransport, RecordingSleeper};
use kapetl_net::{unwrap_java_bytes, KapClient, Lang, USER_AGENT};
use serde_json::json;

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

fn setup(outcomes: Vec<MockOutcome>) -> (KapClient, MockTransport, RecordingSleeper) {
    let transport = MockTransport::new().with(outcomes);
    let sleeps = RecordingSleeper::new();
    let client = KapClient::builder()
        .min_interval(Duration::ZERO)
        .transport(Arc::new(transport.clone()))
        .sleeper(sleeps.sleeper())
        .build();
    (client, transport, sleeps)
}

const HEADER: &str = "aced0005757200025b42acf317f8060854e00200007870";

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn wrap(payload: &[u8]) -> Vec<u8> {
    let mut v = hex(HEADER);
    v.extend(u32::try_from(payload.len()).unwrap().to_be_bytes());
    v.extend(payload);
    v
}

// Client -----------------------------------------------------------------------

#[test]
fn json_success_and_post_payload() {
    let (c, t, _) = setup(vec![MockOutcome::json(r#"{"a": 1}"#)]);
    let v = c.get_json("api/x", Some(&json!({"k": "v"}))).unwrap();
    assert_eq!(v, json!({"a": 1}));
    let r = &t.requests()[0];
    assert_eq!(r.url, "https://www.kap.org.tr/tr/api/x");
    assert_eq!(t.body_json(0), json!({"k": "v"}));
    assert_eq!(r.user_agent, USER_AGENT);
    assert!(USER_AGENT.starts_with(concat!(
        "kap-cli/",
        env!("CARGO_PKG_VERSION"),
        " (+https://github.com/develooper1994/kap-cli)"
    )));
    assert_eq!(r.accept_language, "tr");
    assert_eq!(c.requests(), 1);
}

#[test]
fn site_paths_and_language() {
    let transport = MockTransport::new();
    let c = KapClient::builder()
        .lang(Lang::En)
        .min_interval(Duration::ZERO)
        .transport(Arc::new(transport.clone()))
        .build();
    c.get_json("api/x", None).unwrap();
    c.get_bytes("/_next/data/a.json", None, "*/*").unwrap();
    assert_eq!(
        transport.urls(),
        [
            "https://www.kap.org.tr/en/api/x",
            "https://www.kap.org.tr/_next/data/a.json"
        ]
    );
    assert!("de".parse::<Lang>().is_err());
    assert_eq!("en".parse::<Lang>().unwrap(), Lang::En);
}

#[test]
fn retry_on_503_then_success_with_backoff() {
    let (c, t, s) = setup(vec![
        MockOutcome::status(503),
        MockOutcome::network("down"),
        MockOutcome::json("[]"),
    ]);
    assert_eq!(c.get_json("api/x", None).unwrap(), json!([]));
    assert_eq!(t.requests().len(), 3);
    assert_eq!(s.seconds(), [2, 4]);
}

#[test]
fn no_retry_on_500() {
    let (c, t, s) = setup(vec![MockOutcome::status(500), MockOutcome::json("[]")]);
    let e = c.get_json("api/x", None).unwrap_err();
    assert_eq!(e.status, Some(500));
    assert!(!e.blocked);
    assert_eq!(t.requests().len(), 1);
    assert!(s.durations().is_empty());
}

#[test]
fn retries_exhausted() {
    let (c, t, s) = setup(vec![MockOutcome::status(503); 4]);
    let e = c.get_json("api/x", None).unwrap_err();
    assert_eq!(e.status, Some(503));
    assert_eq!(t.requests().len(), 4);
    assert_eq!(s.seconds(), [2, 4, 8]);
}

#[test]
fn network_error_exhausted_has_no_status() {
    let (c, t, _) = setup(vec![MockOutcome::network("boom"); 4]);
    let e = c.get_json("api/x", None).unwrap_err();
    assert_eq!(e.status, None);
    assert!(e.message.contains("Could not reach KAP") && e.message.contains("boom"));
    assert_eq!(t.requests().len(), 4);
}

#[test]
fn http_429_backoff_retry_after_and_extra_attempts() {
    // 5 retries for 429 (3 + 2), waits 10,20,40,80,160 with Retry-After raising the first.
    let mut outcomes = vec![MockOutcome::status_retry_after(429, "30")];
    outcomes.extend(vec![MockOutcome::status(429); 5]);
    let (c, t, s) = setup(outcomes);
    let e = c.get_json("api/x", None).unwrap_err();
    assert_eq!(t.requests().len(), 6);
    assert_eq!(s.seconds(), [30, 20, 40, 80, 160]);
    assert_eq!(e.status, Some(429));
    assert!(e.blocked);
    assert!(e.message.contains(kapetl_net::WAF_HINT));
}

#[test]
fn http_429_backoff_is_capped_at_300() {
    let (c, _, s) = setup(vec![
        MockOutcome::status_retry_after(429, "9999"),
        MockOutcome::json("[]"),
    ]);
    c.get_json("api/x", None).unwrap();
    assert_eq!(s.seconds(), [300]);
}

#[test]
fn http_403_is_blocked_but_not_retried() {
    let (c, t, _) = setup(vec![MockOutcome::status(403)]);
    let e = c.get_json("api/x", None).unwrap_err();
    assert!(e.blocked);
    assert_eq!(e.status, Some(403));
    assert_eq!(t.requests().len(), 1);
}

#[test]
fn non_json_content_type_and_bad_json() {
    let (c, _, _) = setup(vec![
        MockOutcome::bytes("text/plain", b"x".to_vec()),
        MockOutcome::json("{oops"),
    ]);
    let e = c.get_json("api/x", None).unwrap_err();
    assert!(!e.blocked);
    assert!(e.message.contains("text/plain"));
    assert!(c
        .get_json("api/x", None)
        .unwrap_err()
        .message
        .contains("invalid JSON"));
}

#[test]
fn html_instead_of_json_is_flagged_blocked() {
    let (c, _, _) = setup(vec![MockOutcome::html("<html>blocked</html>")]);
    let e = c.get_json("api/x", None).unwrap_err();
    assert!(e.blocked);
    assert!(e.message.contains(kapetl_net::WAF_HINT));
}

#[test]
fn pacing_waits_between_requests_and_pause_sleeps() {
    let transport = MockTransport::new();
    let sleeps = RecordingSleeper::new();
    let c = KapClient::builder()
        .min_interval(Duration::from_millis(500))
        .transport(Arc::new(transport))
        .sleeper(sleeps.sleeper())
        .build();
    c.get_json("api/x", None).unwrap();
    assert!(
        sleeps.durations().is_empty(),
        "first request is not delayed"
    );
    c.get_json("api/x", None).unwrap();
    let waits = sleeps.durations();
    assert_eq!(waits.len(), 1);
    assert!(waits[0] > Duration::ZERO && waits[0] <= Duration::from_millis(500));
    c.pause(Duration::from_secs(3));
    c.pause(Duration::ZERO);
    assert_eq!(sleeps.durations().last(), Some(&Duration::from_secs(3)));
    assert_eq!(sleeps.durations().len(), 2);
}

#[test]
fn download_streams_to_file() {
    let (c, _, _) = setup(vec![MockOutcome::bytes(
        "application/zip",
        b"PK\x03\x04data".to_vec(),
    )]);
    let dir = std::env::temp_dir().join(format!("kapetl-net-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("a.zip");
    assert_eq!(c.download("api/x", &dest, None).unwrap(), 8);
    assert_eq!(std::fs::read(&dest).unwrap(), b"PK\x03\x04data");
    std::fs::remove_dir_all(&dir).ok();
}

// Java unwrap ------------------------------------------------------------------

#[test]
fn unwrap_java_bytes_cases() {
    let pdf = b"%PDF-1.7\n";
    assert_eq!(unwrap_java_bytes(&wrap(pdf)).unwrap(), pdf);
    assert_eq!(unwrap_java_bytes(pdf).unwrap(), pdf); // pass-through
    assert_eq!(unwrap_java_bytes(b"ab").unwrap(), b"ab"); // too short
                                                          // empty payload
    assert_eq!(unwrap_java_bytes(&wrap(b"")).unwrap(), b"");
    // length mismatch
    let mut bad = hex(HEADER);
    bad.extend(99u32.to_be_bytes());
    bad.extend(pdf);
    assert!(unwrap_java_bytes(&bad)
        .unwrap_err()
        .message
        .contains("invalid file length"));
    // negative length
    let mut neg = hex(HEADER);
    neg.extend((-1i32).to_be_bytes());
    assert!(unwrap_java_bytes(&neg).is_err());
    // truncated after magic
    let mut t = hex("aced0005");
    t.extend(b"zz");
    assert!(unwrap_java_bytes(&t).is_err());
    // truncated header (length field missing)
    let h = hex(HEADER);
    assert!(unwrap_java_bytes(&h)
        .unwrap_err()
        .message
        .contains("truncated header"));
    // cut in the middle of the class description
    assert!(unwrap_java_bytes(&h[..12]).is_err());
    // wrong version
    let mut v = wrap(pdf);
    v[3] = 6;
    assert!(unwrap_java_bytes(&v)
        .unwrap_err()
        .message
        .contains("version"));
    // array of another class ("[I")
    let mut other = wrap(pdf);
    other[9] = b'I';
    assert!(unwrap_java_bytes(&other)
        .unwrap_err()
        .message
        .contains("array of [I"));
}

// Api --------------------------------------------------------------------------

#[test]
fn disclosure_list_rejects_over_91_days_without_request() {
    let (c, t, _) = setup(vec![]);
    let f = DisclosureFilter::default();
    assert!(api::disclosure_list(&c, d(2026, 1, 1), d(2026, 4, 2), &f).is_err()); // 92 days
    assert!(t.requests().is_empty());
    api::disclosure_list(&c, d(2026, 1, 1), d(2026, 4, 1), &f).unwrap(); // 91 days
    assert_eq!(t.body_json(0)["fromDate"], "01.01.2026");
    assert_eq!(t.body_json(0)["toDate"], "01.04.2026");
}

#[test]
fn disclosure_list_body_is_exact() {
    let (c, t, _) = setup(vec![]);
    api::disclosure_list(
        &c,
        d(2026, 1, 1),
        d(2026, 1, 2),
        &DisclosureFilter::default(),
    )
    .unwrap();
    assert_eq!(
        t.requests()[0].url,
        "https://www.kap.org.tr/tr/api/disclosure/list/main"
    );
    assert_eq!(
        t.body_text(0).unwrap(),
        r#"{"fromDate":"01.01.2026","toDate":"02.01.2026","disclosureTypes":null,"mkkMemberOid":null,"memberTypes":["IGS","DDK"]}"#
    );
    let f = DisclosureFilter {
        member_oid: Some("m1"),
        disclosure_types: Some(&["FR"]),
        fund_types: Some(&["BYF"]),
        ..Default::default()
    };
    api::disclosure_list(&c, d(2026, 1, 1), d(2026, 1, 2), &f).unwrap();
    assert_eq!(
        t.body_json(1),
        json!({"fromDate": "01.01.2026", "toDate": "02.01.2026", "disclosureTypes": ["FR"],
               "mkkMemberOid": "m1", "fundTypes": ["BYF"]})
    );
}

#[test]
fn disclosure_list_range_splits_into_windows() {
    let (c, t, _) = setup(vec![
        MockOutcome::json(r#"[{"n":1}]"#),
        MockOutcome::json(r#"[{"n":2},{"n":3}]"#),
    ]);
    let f = DisclosureFilter::default();
    let rows: Vec<_> = api::disclosure_list_range(&c, d(2026, 1, 1), d(2026, 7, 1), &f)
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows.len(), 3);
    let windows: Vec<_> = (0..2)
        .map(|i| {
            let b = t.body_json(i);
            (
                b["fromDate"].as_str().unwrap().to_owned(),
                b["toDate"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        windows,
        [
            ("01.01.2026".into(), "01.04.2026".into()),
            ("02.04.2026".into(), "01.07.2026".into())
        ]
    );
    assert_eq!(t.body_json(0)["memberTypes"], json!(["IGS", "DDK"]));
}

#[test]
fn disclosure_list_range_stops_after_error() {
    let (c, _, _) = setup(vec![MockOutcome::status(500)]);
    let f = DisclosureFilter::default();
    let mut it = api::disclosure_list_range(&c, d(2026, 1, 1), d(2026, 12, 1), &f);
    assert!(it.next().unwrap().is_err());
    assert!(it.next().is_none());
}

#[test]
fn disclosure_detail_empty_raises() {
    let (c, _, _) = setup(vec![
        MockOutcome::json("[]"),
        MockOutcome::json(r#"[{"a":1},{"a":2}]"#),
    ]);
    assert!(api::disclosure_detail(&c, 5).is_err());
    assert_eq!(api::disclosure_detail(&c, 5).unwrap(), json!({"a": 1}));
}

#[test]
fn by_criteria_bodies() {
    let (c, t, _) = setup(vec![]);
    let mut extra = serde_json::Map::new();
    extra.insert("year".into(), json!("2026"));
    let crit = CompanyCriteria {
        member_oids: &["m1"],
        extra,
        ..Default::default()
    };
    api::disclosures_by_criteria(&c, d(2026, 1, 2), d(2026, 3, 4), &crit).unwrap();
    let b = t.body_json(0);
    assert_eq!(
        t.requests()[0].url,
        "https://www.kap.org.tr/tr/api/disclosure/members/byCriteria"
    );
    assert_eq!(b["fromDate"], "2026-01-02");
    assert_eq!(b["toDate"], "2026-03-04");
    assert_eq!(b["memberType"], "IGS");
    assert_eq!(b["mkkMemberOidList"], json!(["m1"]));
    assert_eq!(b["year"], "2026");
    assert_eq!(b["fromSrc"], false);
    assert_eq!(b.as_object().unwrap().len(), 22);

    api::fund_disclosures_by_criteria(&c, d(2026, 1, 2), d(2026, 3, 4), &FundCriteria::default())
        .unwrap();
    let b = t.body_json(1);
    assert_eq!(b["fundTypeList"], json!(["BYF"]));
    assert_eq!(b.as_object().unwrap().len(), 12);
}

#[test]
fn expected_bodies_and_search() {
    let (c, t, _) = setup(vec![]);
    api::expected_company(
        &c,
        d(2026, 1, 2),
        d(2026, 1, 3),
        &ExpectedCompany::default(),
    )
    .unwrap();
    let b = t.body_json(0);
    assert_eq!(
        (b["startDate"].clone(), b["endDate"].clone()),
        (json!("2026-01-02"), json!("2026-01-03"))
    );
    assert_eq!(b["memberTypes"], json!(["IGS"]));
    assert_eq!(b.as_object().unwrap().len(), 14);
    api::expected_fund(&c, d(2026, 1, 2), d(2026, 1, 3), &ExpectedFund::default()).unwrap();
    assert_eq!(t.body_json(1)["fundTypes"], json!(["BYF"]));
    api::search(&c, "aselsan", SearchScope::Smart, "").unwrap();
    assert_eq!(
        t.requests()[2].url,
        "https://www.kap.org.tr/tr/api/search/smart"
    );
    assert_eq!(
        t.body_json(2),
        json!({"keyword": "aselsan", "discClass": "", "lang": "tr", "channel": "WEB"})
    );
}

#[test]
fn urls_are_built_and_quoted() {
    let (c, t, _) = setup(vec![]);
    api::member_search(&c, "TÜPRAŞ a/b").unwrap();
    api::ca_calendar(&c, 2026, 3).unwrap();
    api::ca_calendar_company(&c, 2026, 12, "oid=").unwrap();
    api::financial_report_list(&c, "m1", 2026, 2).unwrap();
    t.push(MockOutcome::json("true"));
    assert!(api::financial_period_exists(&c, 2026, 1).unwrap());
    t.push(MockOutcome::json("false"));
    assert!(!api::financial_period_exists(&c, 2026, 1).unwrap());
    api::disclosure_export(&c, &[1, 2, 3], "excel").unwrap();
    api::full_text_search_page(&c, "genel kurul", 2).unwrap();
    let urls = t.urls();
    assert_eq!(
        urls[0],
        "https://www.kap.org.tr/tr/api/member/filter/T%C3%9CPRA%C5%9E%20a%2Fb"
    );
    assert_eq!(urls[1], "https://www.kap.org.tr/tr/api/ca/allCa/2026/03");
    assert_eq!(
        urls[2],
        "https://www.kap.org.tr/tr/api/ca/filteredCa/2026/12/oid%3D"
    );
    assert_eq!(
        urls[3],
        "https://www.kap.org.tr/tr/api/financialTable/listCompanyExcelMembers/m1/2026/2"
    );
    assert_eq!(
        urls[4],
        "https://www.kap.org.tr/tr/api/financialTable/checkFileExist/2026/1"
    );
    assert_eq!(
        urls[6],
        "https://www.kap.org.tr/tr/api/notification/export/excel/1-2-3"
    );
    assert_eq!(urls[7], "https://www.kap.org.tr/tr/search/genel%20kurul/2");
}

#[test]
fn more_urls() {
    let (c, t, _) = setup(vec![]);
    api::company_items(&c, "IGS", "A").unwrap();
    api::fund_disclosures_by_subject(&c, "f1", "s 1", 365).unwrap();
    api::company_item_history(&c, "m", "k", "N").unwrap();
    api::governance_table_history(&c, "m", "t", "N").unwrap();
    api::disclosure_subjects(&c, "ALL", true).unwrap();
    api::disclosure_subjects(&c, "FR", false).unwrap();
    api::latest_disclosures(&c).unwrap();
    api::company_list_export(&c, "IGS", "A", "excel").unwrap();
    api::fund_list_export(&c, "BYF", "Y", "excel").unwrap();
    api::group_list_export(&c, "indices").unwrap();
    api::sector_page(&c).unwrap();
    let urls: Vec<_> = t
        .urls()
        .iter()
        .map(|u| u.replace("https://www.kap.org.tr/tr/", ""))
        .collect();
    assert_eq!(
        urls,
        [
            "api/company/items/IGS/A",
            "api/disclosure/filter/FILTERYFBF/f1/s%201/365",
            "api/company-detail/get-history/m/k/N",
            "api/cgif/get-history/cgif-table/m/t/N",
            "api/disclosure/subjects/ALL/Y",
            "api/disclosure/subjects/FR/N",
            "api/disclosure/list/light",
            "api/company/generic/excel/IGS/A",
            "api/fund/generic/excel/BYF/Y",
            "api/company/indices/excel",
            "Sektorler",
        ]
    );
    assert!(api::group_list_export(&c, "nope").is_err());
}

#[test]
fn attachment_unwraps_and_refuses_text() {
    let pdf = b"%PDF-1.7\n";
    let (c, t, _) = setup(vec![
        MockOutcome::bytes("application/pdf", wrap(pdf)),
        MockOutcome::bytes("application/pdf", pdf.to_vec()),
        MockOutcome::html("<html/>"),
        MockOutcome::json("{}"),
    ]);
    assert_eq!(
        api::attachment(&c, "o 1").unwrap(),
        ("application/pdf".to_owned(), pdf.to_vec())
    );
    assert_eq!(
        t.urls()[0],
        "https://www.kap.org.tr/tr/api/file/download/o%201"
    );
    assert_eq!(api::attachment(&c, "o2").unwrap().1, pdf);
    assert!(api::attachment(&c, "o3")
        .unwrap_err()
        .message
        .contains("text/html"));
    assert!(api::attachment(&c, "o4")
        .unwrap_err()
        .message
        .contains("application/json"));
}

#[test]
fn attachment_to_file_refuses_existing_destination() {
    let (c, _, _) = setup(vec![
        MockOutcome::bytes("application/pdf", wrap(b"abc")),
        MockOutcome::bytes("application/pdf", wrap(b"abc")),
    ]);
    let dir = std::env::temp_dir().join(format!("kapetl-net-att-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("a.pdf");
    assert_eq!(api::attachment_to_file(&c, "o", &dest).unwrap().1, 3);
    assert_eq!(std::fs::read(&dest).unwrap(), b"abc");
    assert!(api::attachment_to_file(&c, "o", &dest).is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn statement_item_export_checks_signature_and_body() {
    let (c, t, _) = setup(vec![
        MockOutcome::bytes("application/vnd.ms-excel", b"PK\x03\x04xlsx".to_vec()),
        MockOutcome::bytes("text/plain", b"nope".to_vec()),
    ]);
    let out = api::statement_item_export(
        &c,
        &[("m1", "ABC A.Ş.")],
        &[2026],
        &[1, 2],
        &["i1"],
        "GENERAL",
        "IGS",
    )
    .unwrap();
    assert!(out.starts_with(b"PK"));
    assert_eq!(
        t.body_json(0),
        json!({"companyType": "IGS", "mkkMemberIdList": ["m1"], "mkkMemberTitleList": ["ABC A.Ş."],
               "yearList": ["2026"], "periodList": ["1", "2"], "itemIdList": ["i1"],
               "sectors": ["GENERAL"]})
    );
    // field order matches Python's insertion order
    let text = t.body_text(0).unwrap();
    assert!(text.starts_with(r#"{"companyType":"IGS","mkkMemberIdList""#));
    assert!(api::statement_item_export(&c, &[], &[], &[], &[], "GENERAL", "IGS").is_err());
}

#[test]
fn period_end_matches_python() {
    assert_eq!(api::period_end(2026, 1), Some(d(2026, 3, 31)));
    assert_eq!(api::period_end(2026, 2), Some(d(2026, 6, 30)));
    assert_eq!(api::period_end(2026, 3), Some(d(2026, 9, 30)));
    assert_eq!(api::period_end(2026, 4), Some(d(2026, 12, 31)));
    assert_eq!(api::period_end(2026, 5), None);
}

#[test]
fn constants() {
    assert_eq!(MAX_LIST_DAYS, 91);
    assert_eq!(BY_CRITERIA_CAP, 2000);
    assert_eq!(MEMBER_TYPES.len(), 7);
    assert_eq!(FUND_TYPES.len(), 10);
    assert_eq!(DISCLOSURE_CLASSES, ["FR", "ODA", "DUY", "DG", "CA"]);
    assert_eq!(STATEMENT_SECTORS, ["GENERAL", "FINANCE", "INSURANCE"]);
    assert_eq!(GROUP_LISTS, ["indices", "sectors", "markets"]);
    assert_eq!(COMPANY_DOC_GROUPS.len(), 7);
    assert_eq!(FUND_DOC_GROUPS.len(), 7);
}
