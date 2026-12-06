//! The database schema is part of the public interface (see README, "Kararlılık").
//! These tests fail when it changes, so that every change is deliberate: raise
//! `SCHEMA_VERSION`, add an upgrade step, note it in CHANGELOG.md and refresh the snapshot with
//! `UPDATE_SNAPSHOTS=1 cargo test -p kapetl-store --test schema`.

use kapetl_store::{Store, SCHEMA_VERSION};

fn schema_dump(store: &Store) -> String {
    let rows = store
        .query(
            "SELECT type, name, sql FROM sqlite_master \
             WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND substr(name, 1, 18) != 'disclosure_search_' \
             ORDER BY type, name",
            &[],
        )
        .unwrap();
    let mut out = format!("-- schema version {SCHEMA_VERSION}\n");
    for r in rows {
        let sql = r["sql"].as_str().unwrap();
        // whitespace inside statements is not part of the interface
        let sql = sql.split_whitespace().collect::<Vec<_>>().join(" ");
        out.push_str(&format!(
            "-- {} {}\n{sql};\n",
            r["type"].as_str().unwrap(),
            r["name"].as_str().unwrap()
        ));
    }
    out
}

#[test]
fn schema_matches_snapshot() {
    let store = Store::open_in_memory().unwrap();
    let actual = schema_dump(&store);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/schema.sql");
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        actual == expected,
        "the database schema changed. If this is intended: raise SCHEMA_VERSION (if a table changed), \
         add an upgrade step, note it in CHANGELOG.md and run \
         UPDATE_SNAPSHOTS=1 cargo test -p kapetl-store --test schema"
    );
}

#[test]
fn records_schema_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("k.db");
    assert_eq!(
        Store::open(&path).unwrap().schema_version().unwrap(),
        SCHEMA_VERSION
    );
    // reopening keeps it
    assert_eq!(
        Store::open(&path).unwrap().schema_version().unwrap(),
        SCHEMA_VERSION
    );
}

#[test]
fn unnumbered_database_is_upgraded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE companies (mkk_member_oid TEXT PRIMARY KEY, title TEXT, stock_code TEXT);")
        .unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    assert!(store.query("SELECT priority FROM companies", &[]).is_ok());
}

#[test]
fn refuses_newer_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    let err = Store::open(&path)
        .err()
        .expect("newer schema must be refused")
        .to_string();
    assert!(err.contains("newer kapetl"), "{err}");
}

#[test]
fn database_from_0_2_keeps_its_data() {
    // kapetl 0.2 created the same tables but left user_version at 0
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v02.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(kapetl_store::SCHEMA).unwrap();
        conn.execute_batch(
            "INSERT INTO companies(mkk_member_oid, stock_code, title, member_type, state, shares_traded) \
             VALUES ('m1', 'ASELS', 'ASELSAN', 'IGS', 'A', 1); \
             INSERT INTO disclosures(disclosure_index, publish_time, mkk_member_oid, stock_code, title) \
             VALUES (7, '2026-12-04 10:00:00', 'm1', 'ASELS', 'Kâr payı'); \
             INSERT INTO etl_state(key, value) VALUES ('disclosures.until', '2026-12-04');",
        )
        .unwrap();
        let v: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, 0);
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    let rows = store
        .query("SELECT stock_code, listing FROM v_companies", &[])
        .unwrap();
    assert_eq!(rows[0]["stock_code"], "ASELS");
    assert_eq!(rows[0]["listing"], "traded");
    assert_eq!(store.count("disclosures").unwrap(), 1);
    assert_eq!(
        store.get_state("disclosures.until").unwrap().as_deref(),
        Some("2026-12-04")
    );
}
