use std::collections::HashMap;

use jiff::civil::Date;
use kapetl_store::names::{self, NameError};
use kapetl_store::Store;
use kapetl_types::{ItemRecord, ParsedStatement, StatementMeta, StatementRow, StatementValue};
use serde_json::{json, Value};

fn disclosure(index: i64, extra: Value) -> Value {
    let mut basic = extra.as_object().cloned().unwrap_or_default();
    basic.insert("disclosureIndex".into(), json!(index));
    basic
        .entry("publishDate")
        .or_insert(json!("04.12.2026 23:27:01"));
    json!({ "disclosureBasic": basic })
}

fn q(store: &Store, sql: &str) -> Vec<kapetl_store::Row> {
    store.query(sql, &[]).unwrap()
}

fn count(store: &Store, table: &str) -> i64 {
    store.count(table).unwrap()
}

fn statement_fixture() -> ParsedStatement {
    let value = |column: &str, label: &str, v: f64, text: &str| StatementValue {
        column: column.into(),
        column_label: Some(label.into()),
        value: Some(v),
        text: Some(text.into()),
    };
    ParsedStatement {
        meta: StatementMeta {
            company_title: Some("ABC A.Ş.".into()),
            publish_time: Some("2026-04-22 18:23:26".into()),
            disclosure_type: Some("FR".into()),
            year: Some(2026),
            period: Some(1),
            currency: Some("TL".into()),
            scale: Some(1000),
            currency_text: Some("1.000 TL".into()),
            consolidation: Some("Konsolide".into()),
        },
        rows: vec![
            StatementRow {
                role: "finance_role_210015".into(),
                kind: "balance_sheet".into(),
                order: 3,
                label: "VARLIKLAR".into(),
                label_class: None,
                is_abstract: true,
                footnote: None,
                values: vec![],
            },
            StatementRow {
                role: "finance_role_210015".into(),
                kind: "balance_sheet".into(),
                order: 4,
                label: "Nakit ve Nakit Benzerleri".into(),
                label_class: None,
                is_abstract: false,
                footnote: Some("5".into()),
                values: vec![
                    value("4", "Cari Dönem\n31.03.2026", 29086476.0, "29.086.476"),
                    value("5", "Önceki Dönem\n31.12.2025", -1234.0, "(1.234)"),
                ],
            },
        ],
    }
}

#[test]
fn upsert_disclosures_idempotent() {
    let store = Store::open_in_memory().unwrap();
    let rows = vec![
        disclosure(
            1,
            json!({"stockCode": "ABC", "title": "T1", "mkkMemberOid": "m1"}),
        ),
        disclosure(2, json!({"stockCode": "XYZ"})),
        json!({"disclosureBasic": {}}),
    ];
    assert_eq!(store.upsert_disclosures(&rows).unwrap(), 2);
    store.upsert_disclosures(&rows).unwrap();
    assert_eq!(count(&store, "disclosures"), 2);
    let row = &q(
        &store,
        "SELECT * FROM disclosures WHERE disclosure_index = 1",
    )[0];
    assert_eq!(row["publish_time"], "2026-12-04 23:27:01");
    assert_eq!(row["stock_code"], "ABC");
}

#[test]
fn has_fts_enabled_in_bundled_sqlite() {
    let store = Store::open_in_memory().unwrap();
    assert!(store.has_fts, "bundled SQLite must provide FTS5");
}

#[test]
fn store_detail() {
    let store = Store::open_in_memory().unwrap();
    let detail = json!({
        "disclosure": disclosure(7, json!({"title": "Genel Kurul", "summary": "Davet"})),
        "disclosureBody": ["<p>Olağan toplantı</p>", null],
        "attachments": [{"objId": "o1", "fileName": "a.pdf", "fileExtension": "pdf"}]
    });
    assert_eq!(store.store_detail(&detail).unwrap(), 7);
    store.store_detail(&detail).unwrap();
    assert_eq!(
        q(&store, "SELECT text FROM disclosure_bodies")[0]["text"],
        "Olağan toplantı"
    );
    assert_eq!(
        q(&store, "SELECT file_name FROM attachments")[0]["file_name"],
        "a.pdf"
    );
    assert!(
        !q(&store, "SELECT detail_loaded_at FROM disclosures")[0]["detail_loaded_at"].is_null()
    );
    if store.has_fts {
        let hits = store
            .query(
                "SELECT rowid FROM disclosure_search WHERE disclosure_search MATCH ?",
                &[&"toplantı"],
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["rowid"], 7);
    }
}

#[test]
fn store_document_updates_search_and_attachment_path() {
    let store = Store::open_in_memory().unwrap();
    let detail = json!({
        "disclosure": disclosure(8, json!({"title": "Rapor"})),
        "disclosureBody": ["<p>govde</p>"],
        "attachments": [{"objId": "o2", "fileName": "r.pdf", "fileExtension": "pdf"}]
    });
    store.store_detail(&detail).unwrap();
    store
        .store_document("o2", 8, &json!({"kind": "pdf", "pages": 2, "has_text": true, "text": "bağımsız denetim", "fields": {"a": 1}}))
        .unwrap();
    store.set_attachment_path("o2", "x/y.pdf").unwrap();
    assert_eq!(
        q(&store, "SELECT local_path FROM attachments")[0]["local_path"],
        "x/y.pdf"
    );
    let d = &q(&store, "SELECT * FROM documents")[0];
    assert_eq!(
        (
            d["has_text"].clone(),
            d["errors"].clone(),
            d["fields"].clone()
        ),
        (json!(1), json!("[]"), json!("{\"a\":1}"))
    );
    let hits = store
        .query(
            "SELECT rowid FROM disclosure_search WHERE disclosure_search MATCH ?",
            &[&"denetim"],
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
}

#[test]
fn store_statement_and_view() {
    let store = Store::open_in_memory().unwrap();
    let parsed = statement_fixture();
    assert_eq!(
        store
            .store_statement(9, Some("ABC"), Some(2026), Some(1), &parsed, "test", None)
            .unwrap(),
        2
    );
    store
        .store_statement(9, Some("ABC"), Some(2026), Some(1), &parsed, "test", None)
        .unwrap();
    assert_eq!(count(&store, "statements"), 1);
    assert_eq!(count(&store, "statement_cells"), 2);
    let rows = q(
        &store,
        "SELECT column_label, is_current, value FROM v_statement_lines WHERE label LIKE 'Nakit%' ORDER BY column_label",
    );
    let got: Vec<(Value, Value)> = rows
        .iter()
        .map(|r| (r["is_current"].clone(), r["value"].clone()))
        .collect();
    assert_eq!(
        got,
        vec![(json!(1), json!(29086476.0)), (json!(0), json!(-1234.0))]
    );
    assert!(store.has_statement(9).unwrap());
    assert!(!store.has_statement(10).unwrap());
}

fn has_label_index(store: &Store) -> bool {
    store
        .conn()
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name = 'statement_lines_label'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
        == 1
}

#[test]
fn bulk_load_rebuilds_the_label_index_only_for_a_large_load() {
    let store = Store::open_in_memory().unwrap();
    let parsed = statement_fixture();
    let store_one = |index: i64| {
        store
            .store_statement(
                index,
                Some("ABC"),
                Some(2026),
                Some(1),
                &parsed,
                "test",
                None,
            )
            .map(|_| ())
    };
    // An empty database: the load brings more than is stored, so the index goes for it.
    store
        .bulk_load(1, || {
            assert!(!has_label_index(&store));
            store_one(1)
        })
        .unwrap();
    assert!(has_label_index(&store));
    // A load smaller than what is stored keeps the index.
    store_one(2).unwrap();
    store_one(3).unwrap();
    store
        .bulk_load(1, || {
            assert!(has_label_index(&store));
            store_one(4)
        })
        .unwrap();
    // A failed load still gets its index back, and keeps what was stored before the error.
    let failed = store.bulk_load(100, || -> anyhow::Result<()> {
        assert!(!has_label_index(&store));
        store_one(5)?;
        anyhow::bail!("the load stops")
    });
    assert!(failed.is_err());
    assert!(has_label_index(&store));
    assert_eq!(count(&store, "statements"), 5);
    let auto: i64 = store
        .conn()
        .query_row("PRAGMA wal_autocheckpoint", [], |r| r.get(0))
        .unwrap();
    assert_eq!(auto, 1000);
}

#[test]
fn bulk_load_restores_after_a_panic() {
    let store = Store::open_in_memory().unwrap();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = store.bulk_load(10, || -> anyhow::Result<()> {
            assert!(!has_label_index(&store));
            panic!("a parser panicked");
        });
    }));
    assert!(panicked.is_err());
    assert!(has_label_index(&store));
    let auto: i64 = store
        .conn()
        .query_row("PRAGMA wal_autocheckpoint", [], |r| r.get(0))
        .unwrap();
    assert_eq!(auto, 1000);
}

#[test]
fn statement_links_member_by_code() {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_companies(
            &[json!({"mkkMemberOid": "m1", "kapMemberOid": "k1", "stockCode": "TAE, TRBNK", "kapMemberTitle": "X", "payIslemDurumu": "1"})],
            "IGS",
            "A",
        )
        .unwrap();
    assert_eq!(
        store.member_for_code(Some("TAE-TRBNK")).unwrap().as_deref(),
        Some("m1")
    );
    assert_eq!(store.member_for_code(Some("nope")).unwrap(), None);
    store
        .store_statement(
            1,
            Some("TRBNK"),
            Some(2026),
            Some(1),
            &statement_fixture(),
            "t",
            None,
        )
        .unwrap();
    assert_eq!(
        q(&store, "SELECT mkk_member_oid m FROM statements")[0]["m"],
        "m1"
    );
    store
        .conn()
        .execute("UPDATE statements SET mkk_member_oid = NULL", [])
        .unwrap();
    assert_eq!(store.link_statements().unwrap(), 1);
    assert_eq!(
        q(&store, "SELECT mkk_member_oid m FROM statements")[0]["m"],
        "m1"
    );
}

#[test]
fn upsert_expected_company_and_fund() {
    let store = Store::open_in_memory().unwrap();
    let company = json!({"kapTitle": "ABC A.Ş.", "stockCode": "ABC", "subject": "Finansal Rapor",
        "ruleTypeTerm": "Yıllık", "year": 2026, "startDate": "2026-12-01", "endDate": "2026-12-31", "ruleOid": "r1"});
    let fund = json!({"fundName": "Fon A", "fundCode": "FNA", "subject": "Rapor", "ruleType": "Aylık", "startDate": "2026-12-01"});
    assert_eq!(
        store
            .upsert_expected(std::slice::from_ref(&company), "company")
            .unwrap(),
        1
    );
    assert_eq!(
        store
            .upsert_expected(std::slice::from_ref(&fund), "fund")
            .unwrap(),
        1
    );
    store
        .upsert_expected(std::slice::from_ref(&company), "company")
        .unwrap();
    let rows = q(&store, "SELECT * FROM expected_filings ORDER BY scope");
    let got: Vec<(&str, &str, &str, &str)> = rows
        .iter()
        .map(|r| {
            (
                r["scope"].as_str().unwrap(),
                r["title"].as_str().unwrap(),
                r["code"].as_str().unwrap(),
                r["rule_type"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            ("company", "ABC A.Ş.", "ABC", "Yıllık"),
            ("fund", "Fon A", "FNA", "Aylık")
        ]
    );
    assert_eq!(rows[0]["rule_oid"], "r1");
    assert_eq!(rows[0]["year"], "2026");
}

#[test]
fn upsert_ca() {
    let store = Store::open_in_memory().unwrap();
    let days = vec![json!({"date": "2026/12/02",
        "generalMeeting": {"companies": ["A", "B"], "disclosureIndex": [10, 11], "count": 2},
        "dividendPayment": {"companies": ["A"], "disclosureIndex": [12], "count": 1},
        "tenderOffer": null})];
    assert_eq!(store.upsert_ca(&days).unwrap(), 3);
    store.upsert_ca(&days).unwrap();
    let rows = q(&store, "SELECT * FROM ca_events ORDER BY disclosure_index");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["event_date"], "2026-12-02");
    assert_eq!(rows[0]["event_type"], "generalMeeting");
    assert_eq!(rows[1]["company_title"], "B");
}

#[test]
fn state_and_runs() {
    let store = Store::open_in_memory().unwrap();
    store.set_state("k", 1).unwrap();
    store.set_state("k", 2).unwrap();
    assert_eq!(store.get_state("k").unwrap().as_deref(), Some("2"));
    assert_eq!(store.get_state("none").unwrap(), None);
    assert_eq!(store.get_state_or("none", "d").unwrap(), "d");
    let run = store.start_run("job").unwrap();
    store.finish_run(run, "ok", 5, 2, Some("done")).unwrap();
    assert_eq!(q(&store, "SELECT status, rows FROM etl_runs")[0]["rows"], 5);
}

#[test]
fn funds_subjects_items_and_item_values() {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_funds(&[
            json!({"fundOid": "f1", "fundCode": "AFA", "fundName": "Fon", "fundState": "Y"}),
            json!({}),
        ])
        .unwrap();
    assert_eq!(count(&store, "funds"), 1);
    assert_eq!(
        store
            .upsert_subjects(
                &[json!({"subjectOid": "s1", "disclosureClass": "FR", "subject": "x"})],
                true
            )
            .unwrap(),
        1
    );
    assert_eq!(
        q(&store, "SELECT for_company FROM subjects")[0]["for_company"],
        1
    );
    let rec = ItemRecord {
        company_title: "ABC".into(),
        disclosure_index: 5,
        publish_time: None,
        year: 2025,
        period: 4,
        consolidation: "Konsolide".into(),
        currency: Some("TL".into()),
        scale: Some(1),
        layout: "wide".into(),
        item_label: "Hasılat".into(),
        item_id: None,
        value: Some(1.5),
        text: None,
    };
    let map = HashMap::from([("ABC".to_string(), "m1".to_string())]);
    assert_eq!(
        store.upsert_item_values(&[rec], "GENERAL", &map).unwrap(),
        1
    );
    let row = &q(&store, "SELECT * FROM item_values")[0];
    assert_eq!(
        (row["item_id"].as_str(), row["mkk_member_oid"].as_str()),
        (Some("Hasılat"), Some("m1"))
    );
}

#[test]
fn migrates_old_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE companies (mkk_member_oid TEXT PRIMARY KEY, kap_member_oid TEXT, title TEXT, stock_code TEXT,
               member_type TEXT, state TEXT, city TEXT, auditor TEXT, raw TEXT, updated_at TEXT);
             CREATE TABLE statements (statement_id INTEGER PRIMARY KEY AUTOINCREMENT, disclosure_index INTEGER NOT NULL UNIQUE,
               stock_code TEXT, company_title TEXT, year INTEGER, period INTEGER, publish_time TEXT, disclosure_type TEXT,
               consolidation TEXT, currency TEXT, scale INTEGER, source TEXT, loaded_at TEXT);
             INSERT INTO companies(mkk_member_oid, stock_code, member_type, state) VALUES ('m9', 'OLD', 'IGS', 'A');
             INSERT INTO statements(disclosure_index, stock_code) VALUES (1, 'OLD');
             CREATE TABLE statement_values (statement_id INTEGER NOT NULL, role TEXT, kind TEXT, row_order INTEGER,
               label TEXT, label_class TEXT, is_abstract INTEGER, footnote TEXT, column_key TEXT, column_label TEXT,
               is_current INTEGER, value REAL, raw_text TEXT);
             CREATE INDEX statement_values_label ON statement_values(label);
             INSERT INTO statement_values VALUES
               (1, '210000', 'balance_sheet', 1, 'Nakit', NULL, 0, '5', '4', 'Cari Dönem', 1, 10.0, '10'),
               (1, '210000', 'balance_sheet', 1, 'Nakit', NULL, 0, '5', '5', 'Önceki Dönem', 0, 8.0, '8'),
               (1, '210000', 'balance_sheet', 2, 'Toplam', NULL, 1, NULL, '4', 'Cari Dönem', 1, NULL, NULL),
               (1, '310000', 'income_statement', 1, 'Hasılat', NULL, 0, NULL, '4', 'Cari Dönem 3 Aylık', NULL, 3.0, '3');",
        )
        .unwrap();
    }
    let before = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let mut stmt = conn
            .prepare("SELECT * FROM statement_values ORDER BY role, row_order, column_key")
            .unwrap();
        let rows: Vec<String> = stmt
            .query_map([], |r| {
                Ok((0..13)
                    .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
                    .collect::<Vec<_>>()
                    .join("|"))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        rows
    };
    let store = Store::open(&path).unwrap();
    assert_eq!(
        q(&store, "SELECT mkk_member_oid m FROM statements")[0]["m"],
        "m9"
    );
    assert!(
        q(
            &store,
            "SELECT shares_traded, kap_types, priority FROM companies"
        )
        .len()
            == 1
    );
    // the wide table became lines + columns + cells; the view gives the same rows back
    assert_eq!(count(&store, "statement_lines"), 3);
    assert_eq!(count(&store, "statement_cells"), 4);
    let mut stmt = store
        .conn()
        .prepare("SELECT * FROM statement_values ORDER BY role, row_order, column_key")
        .unwrap();
    let after: Vec<String> = stmt
        .query_map([], |r| {
            Ok((0..13)
                .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
                .collect::<Vec<_>>()
                .join("|"))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(before, after);
    let kind: String = store
        .conn()
        .query_row(
            "SELECT type FROM sqlite_master WHERE name = 'statement_values'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kind, "view");
    drop(stmt);
    drop(store);
    Store::open(&path).unwrap(); // opening again keeps the view and data
}

fn company_row(
    oid: &str,
    code: &str,
    title: &str,
    kap_type: &str,
    state: &str,
    traded: &str,
    kap_oid: Option<&str>,
) -> Value {
    json!({"mkkMemberOid": oid, "kapMemberOid": kap_oid.map(String::from).unwrap_or(format!("{oid}{code}")),
           "stockCode": code, "kapMemberTitle": title, "kapMemberType": kap_type,
           "kapMemberState": state, "payIslemDurumu": traded})
}

fn names_store() -> Store {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_companies(
            &[
                company_row(
                    "a1",
                    "ASELS",
                    "ASELSAN ELEKTRONİK SANAYİ VE TİCARET A.Ş.",
                    "IGS",
                    "A",
                    "1",
                    None,
                ),
                company_row("k1", "KCHOL", "KOÇ HOLDİNG A.Ş.", "IGS", "A", "1", None),
                company_row("k2", "KOCFN", "KOÇ FİNANSMAN A.Ş.", "IGS", "A", "0", None),
                company_row(
                    "i1",
                    "ISATR, ISCTR",
                    "TÜRKİYE İŞ BANKASI A.Ş.",
                    "IGS",
                    "A",
                    "1",
                    None,
                ),
            ],
            "IGS",
            "A",
        )
        .unwrap();
    // an old unlisted membership of the same company must not replace the listed one
    store
        .upsert_companies(
            &[company_row(
                "a1",
                "ASELS",
                "ASELSAN ELEKTRONİK SANAYİ VE TİCARET A.Ş.",
                "IGMS",
                "P",
                "0",
                Some("old"),
            )],
            "DK",
            "P",
        )
        .unwrap();
    let g =
        |n: &str, p: i64, c: &str, t: &str| (n.to_string(), Some(p), c.to_string(), t.to_string());
    store
        .replace_groups(
            "indices",
            &[g("BIST 30", 1, "ASELS", "x"), g("BIST 30", 2, "KCHOL", "y")],
        )
        .unwrap();
    store
        .replace_sector_tree(&[
            ("İMALAT".into(), None),
            ("İMALAT".into(), Some("SAVUNMA".into())),
        ])
        .unwrap();
    store
        .replace_groups("sectors", &[g("SAVUNMA", 1, "ASELS", "x")])
        .unwrap();
    store
        .upsert_statement_items(
            &[
                json!({"itemId": "ifrs-full_Assets", "websiteLabel": "Toplam Varlıklar"}),
                json!({"itemId": "ifrs-full_Revenue", "websiteLabel": "Hasılat"}),
            ],
            "GENERAL",
        )
        .unwrap();
    store
}

#[test]
fn company_by_code_name_and_folding() {
    let store = names_store();
    for term in [
        "ASELS",
        "aselsan",
        "Aselsan Elektronik",
        "ISCTR",
        "türkiye iş bankası",
        "turkiye is bankasi",
    ] {
        let row = names::company(&store, term).unwrap();
        assert!(
            ["a1", "i1"].contains(&row["mkk_member_oid"].as_str().unwrap()),
            "{term}"
        );
    }
    assert_eq!(
        names::company(&store, "koç holding").unwrap()["stock_code"],
        "KCHOL"
    );
    // by mkkMemberOid (32 hex)
    store
        .upsert_companies(
            &[company_row(
                "0123456789abcdef0123456789abcdef",
                "ZZZ",
                "Z A.Ş.",
                "IGS",
                "A",
                "1",
                None,
            )],
            "IGS",
            "A",
        )
        .unwrap();
    assert_eq!(
        names::company(&store, "0123456789ABCDEF0123456789ABCDEF").unwrap()["stock_code"],
        "ZZZ"
    );
}

#[test]
fn ambiguous_and_unknown() {
    let store = names_store();
    match names::company(&store, "koç") {
        Err(NameError::Ambiguous(m)) => {
            assert!(m.contains("KCHOL") && m.contains("KOCFN"), "{m}");
            assert!(m.starts_with("'koç' matches several companies:\n  "));
            assert!(m.ends_with("Use a code or a longer name."));
        }
        other => panic!("{other:?}"),
    }
    match names::company(&store, "yok böyle") {
        Err(NameError::Message(m)) => assert!(m.starts_with("No company matches 'yok böyle'.")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn periods_years_classes_items() {
    let store = names_store();
    assert_eq!(names::periods("yıllık").unwrap(), vec![4]);
    assert_eq!(names::periods("6 aylık, yıllık").unwrap(), vec![2, 4]);
    assert_eq!(names::periods("q1-q3").unwrap(), vec![1, 2, 3]);
    assert_eq!(names::periods("tümü").unwrap(), vec![1, 2, 3, 4]);
    assert_eq!(names::periods("").unwrap(), vec![1, 2, 3, 4]);
    assert_eq!(
        names::years("son 3", Date::new(2026, 12, 5).ok()).unwrap(),
        vec![2024, 2025, 2026]
    );
    assert_eq!(
        names::years("2021-2023", None).unwrap(),
        vec![2021, 2022, 2023]
    );
    // a year that is not a date is refused before a range is expanded
    for bad in [
        "0",
        "10000",
        "4294967297",
        "2021-99999999999",
        "son 0",
        "son 99999",
    ] {
        assert!(
            names::years(bad, Date::new(2026, 12, 5).ok()).is_err(),
            "{bad}"
        );
    }
    assert_eq!(names::disclosure_class("özel durum").unwrap(), Some("ODA"));
    assert_eq!(names::disclosure_class("").unwrap(), None);
    assert_eq!(
        names::items(
            &store,
            &["toplam varlıklar", "Hasılat", "ifrs-full_Assets"],
            "GENERAL"
        )
        .unwrap(),
        vec!["ifrs-full_Assets", "ifrs-full_Revenue", "ifrs-full_Assets"]
    );
    assert!(names::periods("on aylık").is_err());
    assert!(names::disclosure_class("???").is_err());
    assert_eq!(names::period_label(4), Some("yıllık"));
}

#[test]
fn groups_and_listing() {
    let store = names_store();
    let (group, members) = names::group_members(&store, "indices", "bist30").unwrap();
    let codes: Vec<&str> = members
        .iter()
        .map(|m| m["stock_code"].as_str().unwrap())
        .collect();
    assert_eq!((group.as_str(), codes), ("BIST 30", vec!["ASELS", "KCHOL"]));
    let rows: HashMap<String, kapetl_store::Row> = q(&store, "SELECT * FROM v_companies")
        .into_iter()
        .map(|r| (r["stock_code"].as_str().unwrap().to_string(), r))
        .collect();
    assert_eq!(rows["ASELS"]["listing"], "traded");
    assert_eq!(rows["KOCFN"]["listing"], "not_traded");
    assert_eq!(rows["ASELS"]["main_sectors"], "İMALAT");
    assert_eq!(rows["ASELS"]["sub_sectors"], "SAVUNMA");
    assert_eq!(q(&store, "SELECT COUNT(*) n FROM memberships")[0]["n"], 5);
}

#[test]
fn find() {
    let store = names_store();
    let found = names::search_all(&store, "aselsan", 20).unwrap();
    assert_eq!(found[0].code.as_deref(), Some("ASELS"));
    assert_eq!(found[0].kind, "company");
}

#[test]
fn fold_rules() {
    assert_eq!(
        names::fold("İSTANBUL Işık ÇAĞRI-ÖŞÜ"),
        "istanbul isik cagri osu"
    );
    assert_eq!(names::fold("  A.Ş.  "), "a s");
}

#[test]
#[ignore]
fn bulk_statement_speed() {
    // run with: cargo test -p kapetl-store --release -- --ignored --nocapture
    fn big(n_rows: usize) -> ParsedStatement {
        let mut p = statement_fixture();
        p.rows.clear();
        for i in 0..n_rows {
            p.rows.push(StatementRow {
                role: "finance_role_210015".into(),
                kind: "balance_sheet".into(),
                order: i64::try_from(i).unwrap(),
                label: format!("Kalem {i}"),
                label_class: None,
                is_abstract: false,
                footnote: None,
                values: (0..5)
                    .map(|c| StatementValue {
                        column: c.to_string(),
                        column_label: Some(if c % 2 == 0 {
                            "Cari Dönem".into()
                        } else {
                            "Önceki Dönem".into()
                        }),
                        value: Some(f64::from(u32::try_from(i).unwrap()) * 1.5),
                        text: Some(format!("{i}")),
                    })
                    .collect(),
            });
        }
        p
    }
    let parsed = big(500); // 2,500 value rows per statement
    for (name, store) in [
        ("memory", Store::open_in_memory().unwrap()),
        ("file", {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("speed.db");
            let _ = dir.keep();
            Store::open(path).unwrap()
        }),
    ] {
        let start = std::time::Instant::now();
        let mut rows = 0;
        for i in 0..200 {
            rows += store
                .store_statement(i, Some("ABC"), Some(2026), Some(1), &parsed, "bench", None)
                .unwrap();
        }
        let secs = start.elapsed().as_secs_f64();
        println!(
            "{name}: {rows} rows in {secs:.3}s = {:.0} rows/s ({:.2} ms/statement)",
            f64::from(u32::try_from(rows).unwrap()) / secs,
            secs * 1000.0 / 200.0
        );
    }
}

#[test]
fn now_is_python_style_utc() {
    let now = kapetl_store::now();
    let b = now.as_bytes();
    assert_eq!(now.len(), 25, "{now}");
    assert!(now.ends_with("+00:00") && b[10] == b' ' && b[4] == b'-' && b[13] == b':');
    assert!(now[..4].parse::<i32>().unwrap() >= 2025);
}
