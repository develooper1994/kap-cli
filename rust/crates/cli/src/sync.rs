//! The explicit v1 write commands ingest only company disclosure headers.
//! Legacy ETL jobs and their checkpoint state remain independent.

use std::io::ErrorKind;
use std::path::Path;

use anyhow::{bail, ensure, Context, Result};
use clap::Subcommand;
use jiff::{civil::Date, ToSpan};
use kapetl_net::{api, KapClient};
use kapetl_store::Store;
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use serde_json::{json, Value};

use crate::pipeline::{Pipeline, DISCLOSURE_START};
use crate::query::{check_schema, date_range, DATASET};

const RECENT_DAYS: i64 = 30;

#[derive(Subcommand)]
pub(crate) enum UpdateDataset {
    /// Load company disclosure headers for the latest 30 Turkish calendar days
    Disclosures,
}

#[derive(Subcommand)]
pub(crate) enum BackfillDataset {
    /// Load company disclosure headers for an inclusive historical date range
    Disclosures {
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
    },
}

pub(crate) struct Request {
    from: Date,
    to: Date,
}

pub(crate) struct Run<'a> {
    request: &'a Request,
    outcome: &'static str,
    pub error: Option<anyhow::Error>,
}

impl Request {
    pub(crate) fn update() -> Result<Self> {
        Ok(Self::recent(market_day()?))
    }

    pub(crate) fn backfill(from: &str, to: &str) -> Result<Self> {
        Self::historical(from, to, market_day()?)
    }

    fn recent(today: Date) -> Self {
        Self {
            from: (today - (RECENT_DAYS - 1).days()).max(DISCLOSURE_START),
            to: today,
        }
    }

    fn historical(from: &str, to: &str, today: Date) -> Result<Self> {
        let (from, to) = date_range(from, to)?;
        ensure!(
            (DISCLOSURE_START..=today).contains(&from) && to <= today,
            "disclosure date range must be within {DISCLOSURE_START}..={today} (Turkish calendar dates)"
        );
        Ok(Self { from, to })
    }

    pub(crate) fn run(&self, path: &Path, client: impl FnOnce() -> KapClient) -> Result<Run<'_>> {
        let store = open_destination(path).context("could not open the KAP archive")?;
        Ok(self.apply(&store, &client()))
    }

    fn apply(&self, store: &Store, client: &KapClient) -> Run<'_> {
        let filter = Pipeline::stream_filter("companies");
        let mut first = self.from;
        let mut completed_window = false;
        loop {
            let days = (api::MAX_LIST_DAYS - 1).min(i64::from((self.to - first).get_days()));
            let stop = first + days.days();
            let result = (|| -> Result<()> {
                let response = api::disclosure_list(client, first, stop, &filter)?;
                let Value::Array(rows) = response else {
                    bail!("disclosure source did not return an array");
                };
                for row in &rows {
                    validate_row(row, first, stop)?;
                }
                if stop == self.to {
                    // Fetch and validation have completed before taking the writer lock.
                    finish(store, &rows)?;
                } else {
                    // Earlier windows are independently durable.
                    store.upsert_disclosures(&rows)?;
                }
                Ok(())
            })();
            if let Err(error) = result {
                return Run {
                    request: self,
                    outcome: if completed_window {
                        "partial"
                    } else {
                        "failed"
                    },
                    error: Some(error.context(format!("disclosure window {first}..={stop}"))),
                };
            }
            completed_window = true;
            if stop == self.to {
                break;
            }
            first = stop + 1.days();
        }
        Run {
            request: self,
            // With neither count known, even an all-empty source attempt is not "current".
            outcome: "updated",
            error: None,
        }
    }
}

impl Run<'_> {
    pub(crate) fn receipt(&self) -> Value {
        json!({
            "dataset": DATASET,
            "requested_range": {
                "from": self.request.from.to_string(),
                "to": self.request.to.to_string(),
            },
            "outcome": self.outcome,
            "changed_rows": null,
            "newly_covered_days": null,
        })
    }
}

fn finish(store: &Store, rows: &[Value]) -> Result<()> {
    let tx = Transaction::new_unchecked(store.conn(), TransactionBehavior::Immediate)?;
    store.upsert_disclosures(rows)?;
    // This optional table belongs to canonical ingestion only. The marker and final
    // window are committed together, with the last successful commit taking precedence.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS local_ingestion_last_run (
            dataset TEXT PRIMARY KEY NOT NULL,
            outcome TEXT NOT NULL CHECK (outcome IN ('current', 'updated')),
            at_utc TEXT NOT NULL
        )",
    )?;
    tx.execute(
        "INSERT INTO local_ingestion_last_run (dataset, outcome, at_utc)
         VALUES (?1, 'updated', strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
         ON CONFLICT(dataset) DO UPDATE SET outcome = excluded.outcome, at_utc = excluded.at_utc",
        [DATASET],
    )?;
    tx.commit()?;
    Ok(())
}

// Before the writable Store can initialize/migrate anything, distinguish a new/empty DB
// or a known KAP schema from an unrelated existing database.
fn open_destination(path: &Path) -> Result<Store> {
    match std::fs::metadata(path) {
        Ok(info) => {
            ensure!(info.is_file(), "archive path is not a regular file");
            if info.len() != 0 {
                let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                let empty: bool = conn.query_row(
                    "SELECT NOT EXISTS (SELECT 1 FROM sqlite_schema)",
                    [],
                    |row| row.get(0),
                )?;
                let version: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
                if !empty || version != 0 {
                    check_schema(&conn)?;
                    conn.prepare("SELECT key, value FROM etl_state LIMIT 0")?;
                }
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)?;
            }
        }
        Err(e) => return Err(e.into()),
    }
    Store::open(path)
}

fn market_day() -> Result<Date> {
    jiff::Timestamp::now()
        .in_tz("Europe/Istanbul")
        .context("cannot determine the Turkish market date")
        .map(|now| now.date())
}

fn validate_row(row: &Value, first: Date, stop: Date) -> Result<()> {
    let basic = &row["disclosureBasic"];
    let id = &basic["disclosureIndex"];
    let index = id.as_i64().or_else(|| id.as_str()?.trim().parse().ok());
    ensure!(
        index.is_some_and(|n| n > 0),
        "disclosure source row has no valid index"
    );
    let stamp = kapetl_types::kap_datetime(basic["publishDate"].as_str())
        .filter(|stamp| stamp.len() == 19 && stamp.as_bytes().get(10) == Some(&b' '))
        .context("disclosure source row has no valid publish time")?;
    let local = jiff::civil::DateTime::strptime("%Y-%m-%d %H:%M:%S", stamp)
        .context("disclosure source row has no valid publish time")?;
    ensure!(
        (first..=stop).contains(&local.date()),
        "disclosure source row is outside the requested window"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use jiff::civil::date;
    use kapetl_net::mock::{MockOutcome, MockTransport, RecordingSleeper};

    use super::*;

    fn setup() -> (Store, Arc<MockTransport>, KapClient) {
        let transport = Arc::new(MockTransport::new());
        let client = KapClient::builder()
            .transport(transport.clone())
            .sleeper(RecordingSleeper::new().sleeper())
            .min_interval(std::time::Duration::ZERO)
            .retries(0)
            .build();
        (Store::open_in_memory().unwrap(), transport, client)
    }

    fn row(id: i64, date: &str) -> Value {
        json!({"disclosureBasic": {"disclosureIndex": id, "publishDate": date,
            "mkkMemberOid": "m1", "stockCode": "ASELS", "title": "Synthetic disclosure"}})
    }

    fn push(transport: &MockTransport, value: Value) {
        transport.push(MockOutcome::json(&value.to_string()));
    }

    #[test]
    fn new_and_existing_kap_destinations_are_accepted() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("nested/kapetl.sqlite");
        let request = Request::recent(date(2026, 12, 6));
        let (_, transport, client) = setup();
        push(&transport, json!([row(1, "06.12.2026 21:00:00")]));
        let run = request.run(&path, || client).unwrap();
        assert_eq!(run.receipt()["outcome"], "updated");
        assert_eq!(
            open_destination(&path)
                .unwrap()
                .count("disclosures")
                .unwrap(),
            1
        );
    }

    #[test]
    fn completion_is_durable_and_empty_attempts_record_no_coverage() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("kap.sqlite");
        let request = Request::recent(date(2026, 12, 6));
        let (_, transport, client) = setup();
        let store = Store::open(&path).unwrap();
        assert!(crate::query::status(&path).unwrap()["last_run"].is_null());

        push(&transport, json!([]));
        let run = request.apply(&store, &client);
        assert_eq!(run.receipt()["outcome"], "updated");
        drop(store);
        // Reopen independently rather than trusting the writer connection.
        let status = crate::query::status(&path).unwrap();
        assert!(status["coverage_days"].is_null());
        assert_eq!(status["last_run"]["outcome"], "updated");
        let stamp = status["last_run"]["at_utc"].as_str().unwrap();
        assert_eq!(stamp.len(), 20);
        assert!(stamp.ends_with('Z'));
        stamp.parse::<jiff::Timestamp>().unwrap();

        // Hold a separate connection's uncommitted update; read status through another.
        let writer = Store::open(&path).unwrap();
        let txn =
            Transaction::new_unchecked(writer.conn(), TransactionBehavior::Immediate).unwrap();
        txn.execute(
            "UPDATE local_ingestion_last_run SET at_utc = '2099-01-01T00:00:00Z' WHERE dataset = ?1",
            [DATASET],
        )
        .unwrap();
        assert_eq!(crate::query::status(&path).unwrap(), status);
        txn.commit().unwrap();
        assert_eq!(
            crate::query::status(&path).unwrap()["last_run"]["at_utc"],
            "2099-01-01T00:00:00Z"
        );

        // The next real completion must supersede that later timestamp by commit order.
        let next_writer = Store::open(&path).unwrap();
        push(&transport, json!([row(33, "06.12.2026 07:00:00")]));
        assert!(request.apply(&next_writer, &client).error.is_none());
        let next = crate::query::status(&path).unwrap();
        assert_ne!(next["last_run"]["at_utc"], "2099-01-01T00:00:00Z");
        assert_eq!(next_writer.count("disclosures").unwrap(), 1);
    }

    #[test]
    fn final_commit_failure_rolls_back_final_rows_and_keeps_prior_success() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("kap.sqlite");
        let store = Store::open(&path).unwrap();
        let (_, transport, client) = setup();
        // Seed a known prior completion and make subsequent evidence writes fail at COMMIT.
        finish(&store, &[]).unwrap();
        store
            .conn()
            .execute_batch(
                "UPDATE local_ingestion_last_run SET at_utc = '2020-01-01T00:00:00Z';
             CREATE TABLE test_parent (id INTEGER PRIMARY KEY);
             CREATE TABLE test_child (
                parent_id INTEGER REFERENCES test_parent(id) DEFERRABLE INITIALLY DEFERRED
             );
             CREATE TRIGGER test_fail_completion AFTER UPDATE ON local_ingestion_last_run
             BEGIN INSERT INTO test_child (parent_id) VALUES (17); END;",
            )
            .unwrap();
        let request = Request::historical("2024-01-01", "2024-04-02", date(2026, 12, 6)).unwrap();
        push(&transport, json!([row(1, "31.03.2024 23:59:59")]));
        push(&transport, json!([row(2, "01.04.2024 08:00:00")]));
        let run = request.apply(&store, &client);
        assert_eq!(run.receipt()["outcome"], "partial");
        assert!(run.error.unwrap().to_string().contains("disclosure window"));
        assert!(store.conn().is_autocommit());
        drop(store);

        let reopened = Store::open(&path).unwrap();
        let ids = reopened
            .query("SELECT disclosure_index FROM disclosures", &[])
            .unwrap();
        assert_eq!(ids[0]["disclosure_index"], 1);
        assert_eq!(ids.len(), 1);
        assert_eq!(
            crate::query::status(&path).unwrap()["last_run"]["at_utc"],
            "2020-01-01T00:00:00Z"
        );

        // Also fail the marker statement itself on a single-window (no credited units) attempt.
        reopened
            .conn()
            .execute_batch(
                "DROP TRIGGER test_fail_completion;
             CREATE TRIGGER test_fail_marker AFTER UPDATE ON local_ingestion_last_run
             BEGIN SELECT RAISE(ABORT, 'simulated metadata failure'); END;",
            )
            .unwrap();
        let recent = Request::recent(date(2026, 12, 6));
        push(&transport, json!([row(3, "06.12.2026 08:00:00")]));
        let run = recent.apply(&reopened, &client);
        assert_eq!(run.receipt()["outcome"], "failed");
        assert!(run.error.is_some());
        assert_eq!(reopened.count("disclosures").unwrap(), 1);
        assert_eq!(
            crate::query::status(&path).unwrap()["last_run"]["at_utc"],
            "2020-01-01T00:00:00Z"
        );
    }

    #[test]
    fn bounded_update_repeats_safely_and_does_not_advance_legacy_markers() {
        let (store, transport, client) = setup();
        store
            .set_state("disclosures.companies.until", "2024-12-30")
            .unwrap();
        let request = Request::recent(date(2026, 12, 6));
        for _ in 0..2 {
            push(&transport, json!([row(1, "07.11.2026 00:00:00")]));
            let run = request.apply(&store, &client);
            assert!(run.error.is_none());
            assert_eq!(
                run.receipt(),
                json!({"dataset":"disclosures", "requested_range":{"from":"2026-11-07","to":"2026-12-06"}, "outcome":"updated",
                    "changed_rows":null, "newly_covered_days":null})
            );
        }
        assert_eq!(store.count("disclosures").unwrap(), 1);
        let runs: i64 = store
            .conn()
            .query_row("SELECT COUNT(*) FROM etl_runs", [], |row| row.get(0))
            .unwrap();
        assert_eq!(runs, 0);
        assert_eq!(
            store.get_state("disclosures.companies.until").unwrap(),
            Some("2024-12-30".into())
        );
        let body = transport.body_json(0);
        assert_eq!(body["fromDate"], "07.11.2026");
        assert_eq!(body["toDate"], "06.12.2026");
        assert_eq!(
            body["memberTypes"],
            json!(["IGS", "YK", "PYS", "BDK", "DK", "DCS", "KVH", "DDK"])
        );
        assert!(body.get("fundTypes").is_none());
    }

    #[test]
    fn backfill_preserves_good_windows_and_never_writes_a_bad_window() {
        let (store, transport, client) = setup();
        let request = Request::historical("2024-01-01", "2024-04-02", date(2026, 12, 6)).unwrap();
        push(&transport, json!([row(1, "31.03.2024 23:59:59")]));
        push(
            &transport,
            json!([row(2, "01.04.2024 00:00:00"), row(3, "03.04.2024 00:00:00")]),
        );
        let run = request.apply(&store, &client);
        assert!(run.error.is_some());
        assert_eq!(
            run.receipt(),
            json!({"dataset":"disclosures", "requested_range":{"from":"2024-01-01","to":"2024-04-02"},
                "outcome":"partial", "changed_rows":null, "newly_covered_days":null})
        );
        assert_eq!(store.count("disclosures").unwrap(), 1);
        assert_eq!(transport.body_json(0)["fromDate"], "01.01.2024");
        assert_eq!(transport.body_json(0)["toDate"], "31.03.2024");
        assert_eq!(transport.body_json(1)["fromDate"], "01.04.2024");
        assert_eq!(transport.body_json(1)["toDate"], "02.04.2024");
        assert!(store
            .get_state("disclosures.companies.from")
            .unwrap()
            .is_none());
    }

    #[test]
    fn empty_response_does_not_claim_coverage_and_first_failure_is_not_partial() {
        let (store, transport, client) = setup();
        let request = Request::recent(date(2026, 12, 6));
        push(&transport, json!([]));
        let run = request.apply(&store, &client);
        assert!(run.error.is_none());
        assert_eq!(run.receipt()["outcome"], "updated");
        assert!(run.receipt()["newly_covered_days"].is_null());

        push(&transport, Value::Null);
        let run = request.apply(&store, &client);
        assert!(run.error.is_some());
        assert_eq!(run.receipt()["outcome"], "failed");

        transport.push(MockOutcome::network("synthetic transport failure"));
        let run = request.apply(&store, &client);
        assert!(run.error.is_some());
        assert_eq!(run.receipt()["outcome"], "failed");
        assert_eq!(store.count("disclosures").unwrap(), 0);
    }
}
