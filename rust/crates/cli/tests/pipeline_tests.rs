//! Offline tests of the ETL jobs: scripted HTTP answers, an in-memory or temp database.

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use jiff::civil::Date;
use kapetl::pipeline::{DetailFilter, Pipeline};
use kapetl_net::mock::{MockOutcome, MockTransport, RecordingSleeper};
use kapetl_net::KapClient;
use kapetl_store::Store;
use serde_json::json;

fn client(transport: &Arc<MockTransport>, sleeper: &RecordingSleeper) -> KapClient {
    KapClient::builder()
        .transport(transport.clone())
        .sleeper(sleeper.sleeper())
        .min_interval(Duration::ZERO)
        .retries(0)
        .build()
}

fn quiet() -> kapetl::pipeline::Log {
    Box::new(|_| {})
}

fn day(y: i16, m: i8, d: i8) -> Date {
    jiff::civil::date(y, m, d)
}

fn disclosure(index: i64, class: &str) -> serde_json::Value {
    json!({"disclosureBasic": {"disclosureIndex": index, "publishDate": "04.12.2026 10:00:00",
        "title": format!("T{index}"), "disclosureClass": class, "mkkMemberOid": "m1", "stockCode": "ABC"}})
}

fn state(store: &Store, key: &str) -> Option<String> {
    store.get_state(key).unwrap()
}

#[test]
fn disclosures_keep_a_watermark_and_overlap() {
    let store = Store::open_in_memory().unwrap();
    let transport = Arc::new(MockTransport::new());
    let sleeper = RecordingSleeper::new();
    let c = client(&transport, &sleeper);
    let mut p = Pipeline::new(&store, Some(&c), quiet());
    p.today = day(2026, 12, 5);

    transport.push(MockOutcome::json(
        &json!([disclosure(1, "ODA"), disclosure(2, "FR")]).to_string(),
    ));
    assert_eq!(p.disclosures(None, None, false, 10).unwrap(), 2);
    assert_eq!(
        state(&store, "disclosures.companies.until").as_deref(),
        Some("2026-12-05")
    );
    assert_eq!(
        state(&store, "disclosures.companies.from").as_deref(),
        Some("2026-11-26")
    );
    let body = transport.body_json(0);
    assert_eq!(body["fromDate"], "26.11.2026");
    assert_eq!(body["toDate"], "05.12.2026");
    assert!(body["memberTypes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t == "DDK"));

    // the next day starts two days before the watermark
    p.today = day(2026, 12, 6);
    transport.push(MockOutcome::json("[]"));
    p.disclosures(None, None, false, 10).unwrap();
    assert_eq!(transport.body_json(1)["fromDate"], "03.12.2026");
    assert_eq!(
        state(&store, "disclosures.companies.until").as_deref(),
        Some("2026-12-06")
    );
    assert_eq!(store.count("disclosures").unwrap(), 2);
}

#[test]
fn long_ranges_are_split_into_91_day_requests() {
    let store = Store::open_in_memory().unwrap();
    let transport = Arc::new(MockTransport::new());
    let sleeper = RecordingSleeper::new();
    let c = client(&transport, &sleeper);
    let p = Pipeline::new(&store, Some(&c), quiet());
    for _ in 0..2 {
        transport.push(MockOutcome::json("[]"));
    }
    // 181 days: 91 + 90
    p.disclosures(Some(day(2026, 1, 1)), Some(day(2026, 6, 30)), false, 30)
        .unwrap();
    assert_eq!(transport.urls().len(), 2);
    let range = |i: usize| {
        let b = transport.body_json(i);
        (
            b["fromDate"].as_str().unwrap().to_string(),
            b["toDate"].as_str().unwrap().to_string(),
        )
    };
    assert_eq!(
        range(0),
        ("01.01.2026".to_string(), "01.04.2026".to_string())
    );
    assert_eq!(
        range(1),
        ("02.04.2026".to_string(), "30.06.2026".to_string())
    );
    // an explicit range does not move the watermark backwards later
    assert_eq!(
        state(&store, "disclosures.companies.from").as_deref(),
        Some("2026-01-01")
    );
}

#[test]
fn interrupted_older_backfill_retries_the_uncovered_window() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("coverage.sqlite");
    let store = Store::open(&db).unwrap();
    store
        .set_state("reference.loaded_on", "2024-10-10")
        .unwrap();
    store
        .set_state("disclosures.companies.from", "2024-10-01")
        .unwrap();
    store
        .set_state("disclosures.companies.until", "2024-10-10")
        .unwrap();

    let transport = Arc::new(MockTransport::new());
    let sleeper = RecordingSleeper::new();
    let c = client(&transport, &sleeper);
    let mut p = Pipeline::new(&store, Some(&c), quiet());
    p.today = day(2024, 10, 10);
    let since = day(2024, 4, 2);
    let mut newer = disclosure(1, "ODA");
    newer["disclosureBasic"]["publishDate"] = json!("20.08.2024 10:00:00");
    let mut older = disclosure(2, "ODA");
    older["disclosureBasic"]["publishDate"] = json!("20.05.2024 10:00:00");

    transport.push(MockOutcome::json(&json!([newer]).to_string()));
    transport.push(MockOutcome::network("simulated interrupted source"));
    assert!(p.build(since, &[], &[], false, 0, false, None).is_err());
    let assert_window = |index: usize, from: &str, until: &str| {
        let body = transport.body_json(index);
        assert_eq!(body["fromDate"], from);
        assert_eq!(body["toDate"], until);
    };
    assert_eq!(
        state(&store, "disclosures.companies.from").as_deref(),
        Some("2024-07-02")
    );
    assert_window(0, "02.07.2024", "30.09.2024");
    assert_window(1, "02.04.2024", "01.07.2024");
    assert_eq!(
        state(&store, "disclosures.companies.until").as_deref(),
        Some("2024-10-10")
    );
    assert_eq!(store.count("disclosures").unwrap(), 1);

    // A fresh process opening the same database must not trust the failed window.
    drop(p);
    drop(store);
    let store = Store::open(&db).unwrap();
    let mut p = Pipeline::new(&store, Some(&c), quiet());
    p.today = day(2024, 10, 10);
    transport.push(MockOutcome::json(&json!([older]).to_string()));
    p.build(since, &[], &[], false, 0, false, None).unwrap();
    assert_window(2, "02.04.2024", "01.07.2024");
    assert_window(3, "08.10.2024", "10.10.2024");
    assert_eq!(
        state(&store, "disclosures.companies.from").as_deref(),
        Some("2024-04-02")
    );
    assert_eq!(
        state(&store, "disclosures.companies.until").as_deref(),
        Some("2024-10-10")
    );
    assert_eq!(store.count("disclosures").unwrap(), 2);
}

#[test]
fn details_mark_missing_disclosures_and_store_bodies() {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_disclosures(&[disclosure(1, "ODA"), disclosure(2, "ODA")])
        .unwrap();
    let transport = Arc::new(MockTransport::new());
    let sleeper = RecordingSleeper::new();
    let c = client(&transport, &sleeper);
    let p = Pipeline::new(&store, Some(&c), quiet());
    // newest first: both have the same time, so order by index is not guaranteed; answer
    // one with a body and the other with HTTP 500
    transport.push(MockOutcome::status(500));
    transport.push(MockOutcome::json(
        &json!([{
            "disclosure": disclosure(1, "ODA"),
            "disclosureBody": ["<p>Temettü &amp; dağıtım</p>"],
            "attachments": [{"objId": "abc123", "fileName": "a.pdf", "fileExtension": "pdf"}]
        }])
        .to_string(),
    ));
    let loaded = p
        .details(&DetailFilter {
            limit: Some(10),
            ..Default::default()
        })
        .unwrap();
    assert!(loaded <= 1);
    let marked = store
        .query(
            "SELECT COUNT(*) n FROM disclosures WHERE detail_loaded_at = 'unavailable'",
            &[],
        )
        .unwrap();
    assert_eq!(marked[0]["n"], 1);
    let runs = store
        .query("SELECT job, status, requests FROM etl_runs", &[])
        .unwrap();
    assert_eq!(runs[0]["job"], "details");
    assert_eq!(runs[0]["status"], "ok");
    assert_eq!(runs[0]["requests"], 2);
}

#[test]
fn blocked_requests_fail_the_run_with_a_hint() {
    let store = Store::open_in_memory().unwrap();
    let transport = Arc::new(MockTransport::new());
    let sleeper = RecordingSleeper::new();
    let c = client(&transport, &sleeper);
    let p = Pipeline::new(&store, Some(&c), quiet());
    transport.push(MockOutcome::html("<html>challenge</html>"));
    let error = p.disclosures(None, None, false, 5).unwrap_err();
    assert!(kapetl::pipeline::is_blocked(&error));
    let runs = store
        .query("SELECT status, message FROM etl_runs", &[])
        .unwrap();
    assert_eq!(runs[0]["status"], "failed");
    assert!(runs[0]["message"].as_str().unwrap().contains("WAF"));
}

#[test]
fn statement_archive_loads_offline_and_resumes() {
    let dir = tempfile::tempdir().unwrap();
    let zip_path = dir.path().join("market.zip");
    {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/data");
        let file = std::fs::File::create(&zip_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, source) in [
            ("ASELS_1500_2025_4.xls", "asels.xls"),
            ("ULUFA_1501_2025_4.xls", "ulufa.xls"),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(&std::fs::read(data.join(source)).unwrap())
                .unwrap();
        }
        zip.start_file("readme.txt", options).unwrap();
        zip.write_all(b"not a statement").unwrap();
        zip.finish().unwrap();
    }
    let db = dir.path().join("kap.sqlite");
    let store = Store::open(&db).unwrap();
    let p = Pipeline::new(&store, None, quiet());
    assert_eq!(p.load_archive_file(&zip_path, false).unwrap(), 2);
    assert_eq!(
        p.load_archive_file(&zip_path, false).unwrap(),
        0,
        "loaded statements are skipped"
    );
    let cells = store.count("statement_cells").unwrap();
    assert!(cells > 1000);
    assert_eq!(
        p.load_archive_file(&zip_path, true).unwrap(),
        2,
        "--force reloads"
    );
    assert_eq!(
        store.count("statement_cells").unwrap(),
        cells,
        "a reload leaves no orphans"
    );
    let kinds = store
        .query(
            "SELECT DISTINCT kind FROM statement_values WHERE statement_id IN \
                (SELECT statement_id FROM statements WHERE stock_code = 'ASELS') ORDER BY kind",
            &[],
        )
        .unwrap();
    assert!(kinds.iter().any(|r| r["kind"] == "balance_sheet"));
    // read layer on top: the financials view of the loaded statement
    store
        .conn()
        .execute_batch(
            "INSERT INTO companies(mkk_member_oid, stock_code, title, member_type, state) \
         VALUES ('m1', 'ASELS', 'ASELSAN ELEKTRONİK', 'IGS', 'A'); \
         UPDATE statements SET mkk_member_oid = 'm1' WHERE stock_code = 'ASELS';",
        )
        .unwrap();
    let (heading, rows) =
        kapetl::read::financials(&store, "aselsan", None, None, "bilanço", false).unwrap();
    assert!(heading.starts_with("ASELS"), "{heading}");
    assert!(rows.iter().any(|r| r["line"]
        .as_str()
        .is_some_and(|l| l.contains("TOPLAM VARLIKLAR"))));
}

#[test]
fn offline_pipeline_refuses_network_jobs() {
    let store = Store::open_in_memory().unwrap();
    let p = Pipeline::new(&store, None, quiet());
    let error = p.reference().unwrap_err();
    assert!(error.to_string().contains("offline"));
}

#[test]
fn parse_date_takes_the_iso_date_prefix() {
    use kapetl::pipeline::parse_date;
    assert_eq!(parse_date("2026-12-05").unwrap(), day(2026, 12, 5));
    assert_eq!(parse_date("2026-12-05 10:11:12").unwrap(), day(2026, 12, 5));
    assert!(parse_date("05.12.2026").is_err());
    assert!(parse_date("2026-02-30").is_err());
}

#[test]
fn refresh_fetches_only_what_the_read_needs() {
    let store = Store::open_in_memory().unwrap();
    let transport = Arc::new(MockTransport::new());
    let sleeper = RecordingSleeper::new();
    let c = client(&transport, &sleeper);
    let mut p = Pipeline::new(&store, Some(&c), quiet());
    p.today = day(2026, 12, 5);
    // names were loaded today: Refresh::Names asks nothing
    store
        .set_state("reference.loaded_on", "2026-12-05")
        .unwrap();
    p.refresh(kapetl::pipeline::Refresh::Names).unwrap();
    assert_eq!(c.requests(), 0);
    // company reads: new company disclosures (one request), then statements for new
    // financial-report disclosures (none here, so no archive request)
    transport.push(MockOutcome::json(
        &json!([disclosure(1, "ODA")]).to_string(),
    ));
    let summary = p.refresh(kapetl::pipeline::Refresh::Statements).unwrap();
    assert_eq!(summary["disclosures"], 1);
    assert_eq!(summary["statements"], 0);
    assert_eq!(c.requests(), 1);
    let news = kapetl::read::news(&store, None, 7, None, 10, p.today).unwrap();
    assert_eq!(news.len(), 1, "the read sees the refreshed row");
}
