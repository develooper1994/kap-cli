use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

use kapetl_store::Store;
use rusqlite::params;
use serde_json::{json, Value};

fn query(path: &Path, symbol: &str, from: &str, to: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kapetl"))
        .arg("--db")
        .arg(path)
        .args([
            "query",
            "disclosures",
            "--symbol",
            symbol,
            "--from",
            from,
            "--to",
            to,
            "--format",
            "json",
        ])
        .output()
        .unwrap()
}

fn fixture(path: &Path) -> Store {
    let store = Store::open(path).unwrap();
    store
        .conn()
        .execute(
            "INSERT INTO companies (mkk_member_oid, stock_code) VALUES ('member', 'ASELS')",
            [],
        )
        .unwrap();
    store
}

#[test]
fn reads_inclusive_days_by_member_not_display_code() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kap.sqlite");
    let store = fixture(&path);
    for (id, stamp, oid, code) in [
        (1, "2026-12-01 00:00:00", "member", Some("ASELS")),
        (2, "2026-12-03 23:59:59", "member", None),
        (3, "2026-12-03 23:59:59", "member", Some("OLD")),
        (4, "2026-12-04 00:00:00", "member", Some("ASELS")),
        (5, "2026-11-30 23:59:59", "member", Some("ASELS")),
        (6, "2026-12-02 10:00:00", "unrelated", Some("ASELS")),
    ] {
        store.conn().execute(
            "INSERT INTO disclosures (disclosure_index, publish_time, mkk_member_oid, stock_code, title)
             VALUES (?1, ?2, ?3, ?4, 'Synthetic filing')",
            params![id, stamp, oid, code],
        ).unwrap();
    }
    drop(store);
    let before = std::fs::read(&path).unwrap();
    let result = query(&path, "asels", "2026-12-01", "2026-12-03");
    assert!(result.status.success(), "{:?}", result);
    assert!(result.stderr.is_empty());
    let parsed: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(parsed.as_object().unwrap().len(), 6);
    assert_eq!(parsed["api_version"], "v1");
    assert_eq!(parsed["dataset"], "disclosures");
    assert_eq!(parsed["source"], "local");
    assert_eq!(
        parsed["query"],
        json!({"symbol": "ASELS", "from": "2026-12-01", "to": "2026-12-03"})
    );
    assert_eq!(parsed["coverage"], json!({"state":"unknown"}));
    let rows = parsed["rows"].as_array().unwrap();
    let ids: Vec<i64> = rows
        .iter()
        .map(|row| row["disclosure_index"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [1, 2, 3]);
    assert_eq!(rows[2]["code"], "OLD");
    assert!(rows[1]["code"].is_null());
    assert_eq!(rows[0]["title"], "Synthetic filing");
    assert_eq!(rows[0]["link"], "https://www.kap.org.tr/tr/Bildirim/1");

    let empty = query(&path, "ASELS", "2026-11-01", "2026-11-01");
    assert!(empty.status.success(), "{:?}", empty);
    let parsed: Value = serde_json::from_slice(&empty.stdout).unwrap();
    assert_eq!(parsed["rows"], json!([]));
    assert_eq!(parsed["coverage"], json!({"state":"unknown"}));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn rejects_bad_arguments_before_open_and_never_creates_missing_archive() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("absent").join("kap.sqlite");
    for (symbol, from, to, why) in [
        ("ASELS", "2026-12-01", "2026-12-02", "archive_missing"),
        ("ASELS", "2026-12-02", "2026-12-01", "invalid_query"),
        ("ASELS", "2026-02-29", "2026-12-02", "invalid_query"),
        (
            "ASELS",
            "2026-12-01T00:00:00",
            "2026-12-02",
            "invalid_query",
        ),
        ("AŞELS", "2026-12-01", "2026-12-02", "invalid_query"),
        (
            "12345678901234567",
            "2026-12-01",
            "2026-12-02",
            "invalid_query",
        ),
        ("ASELS", "2020-01-01", "2030-01-08", "invalid_query"),
        ("AZ-a_2", "2020-01-01", "2030-01-07", "archive_missing"),
    ] {
        let result = query(&path, symbol, from, to);
        assert!(!result.status.success(), "{:?}", result);
        assert!(result.stdout.is_empty());
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert!(stderr.contains(why), "expected {why}: {stderr}");
        assert!(!path.parent().unwrap().exists());
    }
}

#[test]
fn rejects_overflow_without_returning_partial_json() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kap.sqlite");
    let store = fixture(&path);
    store.conn().execute_batch(
        "WITH RECURSIVE ids(id) AS (VALUES (1) UNION ALL SELECT id + 1 FROM ids WHERE id < 1000)
         INSERT INTO disclosures (disclosure_index, publish_time, mkk_member_oid)
         SELECT id, '2026-12-01 12:00:00', 'member' FROM ids;",
    ).unwrap();
    let full = query(&path, "ASELS", "2026-12-01", "2026-12-01");
    assert!(full.status.success(), "{:?}", full.stderr);
    let parsed: Value = serde_json::from_slice(&full.stdout).unwrap();
    assert_eq!(parsed["rows"].as_array().unwrap().len(), 1000);
    store
        .conn()
        .execute_batch(
            "INSERT INTO disclosures (disclosure_index, publish_time, mkk_member_oid)
         VALUES (1001, '2026-12-01 12:00:00', 'member');",
        )
        .unwrap();
    drop(store);
    let overflow = query(&path, "ASELS", "2026-12-01", "2026-12-01");
    assert!(!overflow.status.success(), "{:?}", overflow);
    assert!(overflow.stdout.is_empty());
    assert!(String::from_utf8(overflow.stderr)
        .unwrap()
        .contains("row_limit"));
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn launch(path: &Path, local: bool) -> (Running, SocketAddr) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kapetl"));
    command.arg("--db").arg(path).arg("serve");
    if local {
        let mut child = Running(
            command
                .args(["--local", "--port", "0"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut line = String::new();
        BufReader::new(child.0.stdout.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        let address = line
            .trim()
            .strip_prefix("LISTENING http://")
            .unwrap_or_else(|| panic!("unexpected readiness line: {line}"))
            .parse()
            .unwrap();
        (child, address)
    } else {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let mut child = Running(
            command
                .arg("--address")
                .arg(address.to_string())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut line = String::new();
        BufReader::new(child.0.stderr.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(line.contains("kapetl API on"), "{line}");
        (child, address)
    }
}

fn request(addr: SocketAddr, method: &str, path: &str) -> (String, Value) {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.0\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (headers, body) = response.split_once("\r\n\r\n").unwrap();
    (
        headers.to_string(),
        serde_json::from_str(body)
            .unwrap_or_else(|e| panic!("{method} {path}: {e}, response {response:?}")),
    )
}

#[test]
fn canonical_http_is_read_only_and_matches_the_cli() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("absent").join("kap.sqlite");
    let (_server, addr) = launch(&path, true);
    let (_, caps) = request(addr, "GET", "/v1/capabilities");
    assert_eq!(caps["datasets"], json!(["disclosures"]));
    assert_eq!(
        caps["operations"],
        json!(["getCapabilities", "queryDisclosures", "getStatus"])
    );
    const URI: &str = "/v1/datasets/disclosures?symbol=asels&from=2026-12-01&to=2026-12-03";
    let (headers, body) = request(addr, "GET", URI);
    assert!(headers.contains(" 503 "));
    assert!(headers.contains("application/problem+json"));
    assert_eq!(body["code"], "archive_missing");
    assert!(!body.to_string().contains("kap.sqlite"));
    for uri in [
        "/v1/datasets/disclosures?symbol=ASELS&from=2026-12-01&to=2026-12-03&symbol=ASELS",
        "/v1/datasets/disclosures?symbol=ASELS&from=2026-12-01&to=2026-12-03&refresh=true",
        "/v1/datasets/disclosures?symbol=ASELS&from=1900-02-29&to=1900-03-01",
    ] {
        let (headers, body) = request(addr, "GET", uri);
        assert!(headers.contains(" 400 "));
        assert_eq!(body["code"], "invalid_query");
    }
    let (headers, body) = request(addr, "POST", URI);
    assert!(headers.contains(" 405 "));
    assert!(headers.to_ascii_lowercase().contains("allow: get"));
    assert_eq!(body["code"], "method_not_allowed");
    let (_, body) = request(addr, "GET", "/latest");
    assert_eq!(body["code"], "not_found");
    assert!(!path.parent().unwrap().exists());

    std::fs::create_dir(path.parent().unwrap()).unwrap();
    let store = fixture(&path);
    store
        .conn()
        .execute(
            "INSERT INTO disclosures (disclosure_index,publish_time,mkk_member_oid)
             VALUES (42,'2026-12-02 14:00:00','member')",
            [],
        )
        .unwrap();
    drop(store);
    let before = std::fs::read(&path).unwrap();
    let (headers, body) = request(addr, "GET", URI);
    assert!(headers.contains(" 200 "));
    assert_eq!(body["rows"][0]["disclosure_index"], 42);
    let output = query(&path, "asels", "2026-12-01", "2026-12-03");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        body,
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let (_legacy, legacy_addr) = launch(&path, false);
    let (headers, caps) = request(legacy_addr, "GET", "/v1/capabilities");
    assert!(headers.contains(" 200 "));
    assert_eq!(caps["datasets"], json!([]));
    let (headers, body) = request(legacy_addr, "GET", URI);
    assert!(headers.contains(" 404 "));
    assert!(body.get("error").is_some());
    let (headers, _) = request(legacy_addr, "GET", "/status");
    assert!(headers.contains(" 200 "));
}

#[test]
fn local_mode_refuses_non_loopback_and_live_flags_before_opening_archive() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("untouched").join("kap.sqlite");
    for (args, message) in [
        (&["--address", "0.0.0.0:0"][..], "loopback"),
        (&["--live"][..], "cannot be used with"),
        (
            &["--port", "0", "--address", "127.0.0.1:0"][..],
            "cannot be used with",
        ),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_kapetl"))
            .arg("--db")
            .arg(&path)
            .args(["serve", "--local"])
            .args(args)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(message),
            "{result:?}"
        );
        assert!(!path.parent().unwrap().exists());
    }
}

#[test]
fn canonical_status_matches_across_cli_and_http_without_claiming_coverage() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("untouched").join("kap.sqlite");
    let status = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_kapetl"))
            .arg("--db")
            .arg(&path)
            .arg("status")
            .args(args)
            .output()
            .unwrap()
    };
    let (_server, addr) = launch(&path, true);
    let (headers, error) = request(addr, "GET", "/v1/status");
    assert!(headers.contains(" 503 "));
    assert!(headers.contains("application/problem+json"));
    assert_eq!(error["code"], "archive_missing");
    let output = status(&["--local", "--format", "json"]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("archive_missing"));
    let output = status(&["--local", "--format", "table"]);
    assert!(!output.status.success());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("archive_missing"));
    let (_, body) = request(addr, "GET", "/v1/status?dataset=funds");
    assert_eq!(body["code"], "not_found");
    let (headers, body) = request(addr, "POST", "/v1/status");
    assert!(headers.contains(" 405 "));
    assert_eq!(body["code"], "method_not_allowed");
    assert!(!path.parent().unwrap().exists());

    std::fs::create_dir(path.parent().unwrap()).unwrap();
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute("CREATE TABLE unrelated (value TEXT)", [])
            .unwrap();
    }
    let invalid_archive = std::fs::read(&path).unwrap();
    let output = status(&["--local"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("archive_error"));
    let (headers, body) = request(addr, "GET", "/v1/status");
    assert!(headers.contains(" 500 "));
    assert_eq!(body["code"], "archive_error");
    assert_eq!(std::fs::read(&path).unwrap(), invalid_archive);
    std::fs::remove_file(&path).unwrap();

    let expected = json!({
        "api_version": "v1",
        "dataset": "disclosures",
        "source": "local",
        "coverage_days": null,
        "last_run": null,
    });
    let store = fixture(&path);
    let (headers, body) = request(addr, "GET", "/v1/status");
    assert!(headers.contains(" 200 "));
    assert_eq!(body, expected);

    // Generic run envelopes and coarse watermarks do not prove which disclosure dates
    // are covered or whether a successful job applied to this dataset.
    store
        .set_state("disclosures.companies.from", "2026-01-01")
        .unwrap();
    store
        .set_state("disclosures.companies.until", "2026-12-01")
        .unwrap();
    for (job, outcome) in [
        ("disclosures", Some("ok")),
        ("disclosures", Some("failed")),
        ("disclosures", None),
        ("reference", Some("ok")),
    ] {
        let id = store.start_run(job).unwrap();
        if let Some(outcome) = outcome {
            store.finish_run(id, outcome, 8, 1, None).unwrap();
        }
    }
    drop(store);
    let before = std::fs::read(&path).unwrap();
    let (headers, body) = request(addr, "GET", "/v1/status");
    assert!(headers.contains(" 200 "));
    assert_eq!(body, expected);
    let output = status(&["--local", "--format", "json"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        body
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let output = status(&[]);
    assert!(output.status.success(), "{output:?}");
    let legacy = serde_json::from_slice::<Value>(&output.stdout).unwrap();
    assert_eq!(legacy["state"]["disclosures.companies.from"], "2026-01-01");
    assert_eq!(legacy["recent_runs"].as_array().unwrap().len(), 4);
    assert!(legacy.get("coverage_days").is_none());

    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE local_ingestion_last_run (
               dataset TEXT PRIMARY KEY NOT NULL, outcome TEXT NOT NULL, at_utc TEXT NOT NULL
             );
             INSERT INTO local_ingestion_last_run VALUES ('other', 'updated', '2026-12-01T12:00:00Z');",
        ).unwrap();
        let (_, body) = request(addr, "GET", "/v1/status");
        assert_eq!(body, expected); // Missing disclosure evidence is not another dataset's run.
        conn.execute(
            "INSERT INTO local_ingestion_last_run VALUES ('disclosures', 'updated', '2026-12-03T12:00:00Z')",
            [],
        ).unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let (headers, body) = request(addr, "GET", "/v1/status");
    assert!(headers.contains(" 200 "));
    assert!(body["coverage_days"].is_null());
    assert_eq!(
        body["last_run"],
        json!({"outcome":"updated","at_utc":"2026-12-03T12:00:00Z"})
    );
    let output = status(&["--local", "--format", "json"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        body
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);

    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE local_ingestion_last_run SET at_utc = '2026-12-03T13:00:00+01:00'
             WHERE dataset = 'disclosures'",
            [],
        )
        .unwrap();
    }
    let (headers, body) = request(addr, "GET", "/v1/status");
    assert!(headers.contains(" 500 "));
    assert_eq!(body["code"], "archive_error");
    let output = status(&["--local"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("archive_error"));
}
