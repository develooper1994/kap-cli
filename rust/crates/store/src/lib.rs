//! SQLite storage for KAP data (port of `kapetl/db.py` and `kapetl/names.py`).
//!
//! Every loader is an upsert, so jobs can be re-run safely. Bulk loaders run inside a
//! savepoint (a transaction when none is open) and use cached prepared statements.
//! Errors are `anyhow::Error`; the [`names`] module uses [`names::NameError`], which converts
//! into `anyhow::Error`.
//!
//! Part of [kapetl](https://github.com/develooper1994/kap-cli). Its Rust API serves the `kapetl`
//! command and Python package and may change in any release; the stable interfaces are the
//! command line, the database schema and the Python API (README, "Kararlılık").

pub mod names;
mod pyval;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{bail, Context, Result};
use kapetl_types::{GroupMember, ItemRecord, ParsedStatement};
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension, ToSql};
use serde_json::Value;

use pyval::{json_text, kap_datetime_value, or, py_bool, py_int, py_str, truthy, P};

/// One query result row: column name to JSON value, in column order.
pub type Row = serde_json::Map<String, Value>;

/// The database schema (tables, views, data_sources rows).
pub const SCHEMA: &str = include_str!("../schema.sql");
/// Optional FTS5 table.
pub const FTS_SCHEMA: &str = include_str!("../schema_fts.sql");

/// One parsed statement for [`Store::store_statements`]; the arguments of
/// [`Store::store_statement`].
#[derive(Debug, Clone, Copy)]
pub struct StatementToStore<'a> {
    pub disclosure_index: i64,
    pub stock_code: Option<&'a str>,
    pub year: Option<i64>,
    pub period: Option<i64>,
    pub parsed: &'a ParsedStatement,
}

/// Undoes what [`Store::bulk_load`] changed: checkpoint setting first, then the label index.
/// `restore` reports errors; dropping an armed guard (a panic in the load) restores quietly.
struct BulkLoadGuard<'a> {
    store: &'a Store,
    autocheckpoint: i64,
    rebuild_label_index: bool,
    armed: bool,
}

impl BulkLoadGuard<'_> {
    fn restore(&self) -> Result<()> {
        let conn = &self.store.conn;
        let checkpoint = conn.pragma_update(None, "wal_autocheckpoint", self.autocheckpoint);
        if self.rebuild_label_index {
            self.store.commit()?;
            conn.execute_batch(
                "CREATE INDEX IF NOT EXISTS statement_lines_label ON statement_lines(label)",
            )?;
        }
        checkpoint?;
        Ok(())
    }
}

impl Drop for BulkLoadGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            // best effort while unwinding: there is no caller left to report an error to
            let _ = self.store.conn.execute_batch("ROLLBACK");
            let _ = self.restore();
        }
    }
}

/// Version of the database schema, kept in `PRAGMA user_version`.
///
/// Raise it whenever [`SCHEMA`] changes a table (not only a view), add the step that brings a
/// database of the previous version up to date to `Store::upgrade`, and refresh the schema
/// snapshot (`UPDATE_SNAPSHOTS=1 cargo test -p kapetl-store --test schema`).
/// Version 0 means a database made before the schema was numbered (kapetl 0.1 and 0.2).
pub const SCHEMA_VERSION: i64 = 1;

/// Corporate action event kinds read by [`Store::upsert_ca`].
pub const CA_TYPES: [&str; 7] = [
    "generalMeeting",
    "capitalIncreaseDecrease",
    "dividendPayment",
    "mergerDemergerAssignSubject",
    "retirementRight",
    "saleOutRight",
    "tenderOffer",
];

const TABLES: [&str; 17] = [
    "companies",
    "memberships",
    "funds",
    "company_groups",
    "sector_tree",
    "subjects",
    "statement_items",
    "disclosures",
    "disclosure_bodies",
    "attachments",
    "statements",
    "statement_lines",
    "statement_cells",
    "documents",
    "item_values",
    "expected_filings",
    "ca_events",
];

/// 1 for the reporting period's column, 0 for the comparative one, else None.
fn is_current(label: Option<&str>) -> Option<i64> {
    let label = label.unwrap_or("");
    if label.starts_with("Cari Dönem") || label.starts_with("Current Period") {
        Some(1)
    } else if label.starts_with("Önceki Dönem")
        || label.starts_with("Prior Period")
        || label.starts_with("Previous Period")
    {
        Some(0)
    } else {
        None
    }
}

/// UTC timestamp like Python's `datetime.now(timezone.utc).replace(microsecond=0).isoformat(sep=" ")`.
pub fn now() -> String {
    jiff::Timestamp::now()
        .strftime("%Y-%m-%d %H:%M:%S+00:00")
        .to_string()
}

static SCRIPT_STYLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<script\b.*?</script>|<style\b.*?</style>").unwrap());
static BREAKS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|</(?:p|div|tr|li|h\d)>").unwrap());
static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static BLANKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t\r\f\v]+").unwrap());
static BLANK_LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n+").unwrap());

/// Plain text from an HTML fragment, for full-text search.
pub fn html_text(markup: &str) -> String {
    let m = SCRIPT_STYLE.replace_all(markup, " ");
    let m = BREAKS.replace_all(&m, "\n");
    let m = TAGS.replace_all(&m, " ");
    let m = html_escape::decode_html_entities(&m);
    let m = BLANKS.replace_all(&m, " ");
    BLANK_LINES.replace_all(&m, "\n").trim().to_string()
}

fn code_parts(text: &str, with_dash: bool) -> impl Iterator<Item = &str> {
    text.split(move |c: char| c == ',' || c.is_whitespace() || (with_dash && c == '-'))
        .filter(|s| !s.is_empty())
}

/// SQLite store. Not `Sync` (it owns one connection); open one per thread if needed.
pub struct Store {
    conn: Connection,
    /// Whether the SQLite build has FTS5 and the full-text table exists.
    pub has_fts: bool,
    code_map: RefCell<Option<HashMap<String, String>>>,
}

impl Store {
    /// Open (creating and migrating) a database file; `":memory:"` also works.
    pub fn open(path: impl AsRef<Path>) -> Result<Store> {
        let conn = Connection::open(path.as_ref())
            .with_context(|| format!("cannot open {}", path.as_ref().display()))?;
        Self::init(conn)
    }

    /// Open a private in-memory database.
    pub fn open_in_memory() -> Result<Store> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Store> {
        conn.busy_timeout(std::time::Duration::from_secs(30))?;
        conn.set_prepared_statement_cache_capacity(128);
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.pragma_update(None, "cache_size", -65536)?; // 64 MiB
        conn.pragma_update(None, "mmap_size", 268_435_456i64)?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            bail!(
                "this database has schema version {version}, made by a newer kapetl; \
                 this kapetl reads up to version {SCHEMA_VERSION}: upgrade kapetl"
            );
        }
        let mut store = Store {
            conn,
            has_fts: false,
            code_map: RefCell::new(None),
        };
        let relink = store.migrate()?;
        let split = store.object_type("statement_values")?.as_deref() == Some("table");
        if split {
            // statement_values was a wide table before 0.2; keep its rows and split them below
            store.conn.execute_batch(
                "ALTER TABLE statement_values RENAME TO statement_values_v1; \
                 DROP INDEX IF EXISTS statement_values_statement; DROP INDEX IF EXISTS statement_values_label;")?;
        }
        store.conn.execute_batch(SCHEMA)?;
        if split {
            store.split_statement_values()?;
        }
        if relink {
            store.link_statements()?;
        }
        store.upgrade(version)?;
        store.has_fts = store.conn.execute_batch(FTS_SCHEMA).is_ok();
        Ok(store)
    }

    /// Run the numbered schema steps from `from` up to [`SCHEMA_VERSION`] and record the version.
    ///
    /// Databases from before numbering (version 0) are brought up by [`Store::migrate`], which
    /// looks at the columns that exist; every later change gets a step here, e.g.
    /// `if from < 2 { self.conn.execute_batch("ALTER TABLE ...")?; }`.
    fn upgrade(&self, from: i64) -> Result<()> {
        if from < SCHEMA_VERSION {
            self.conn
                .pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        Ok(())
    }

    /// Schema version of the open database (`PRAGMA user_version`).
    pub fn schema_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    /// Bring databases made by older versions up to the current schema; true when statements
    /// need relinking to companies.
    fn migrate(&self) -> Result<bool> {
        let columns = self.columns("statements")?;
        let company_columns = self.columns("companies")?;
        for (name, ty) in [
            ("shares_traded", "INTEGER"),
            ("kap_types", "TEXT"),
            ("priority", "INTEGER"),
        ] {
            if !company_columns.is_empty() && !company_columns.iter().any(|c| c == name) {
                self.conn
                    .execute_batch(&format!("ALTER TABLE companies ADD COLUMN {name} {ty}"))?;
            }
        }
        self.conn.execute_batch("DROP VIEW IF EXISTS v_companies")?;
        let relink = !columns.is_empty() && !columns.iter().any(|c| c == "mkk_member_oid");
        if relink {
            self.conn
                .execute_batch("ALTER TABLE statements ADD COLUMN mkk_member_oid TEXT")?;
        }
        // views are cheap: recreate them so that their definition follows the code
        self.conn.execute_batch(
            "DROP VIEW IF EXISTS v_statement_lines; DROP VIEW IF EXISTS v_latest_statements",
        )?;
        if self.object_type("statement_values")?.as_deref() == Some("view") {
            self.conn.execute_batch("DROP VIEW statement_values")?;
        }
        Ok(relink)
    }

    fn object_type(&self, name: &str) -> Result<Option<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT type FROM sqlite_master WHERE name = ?")?;
        let mut rows = stmt.query([name])?;
        Ok(match rows.next()? {
            Some(r) => Some(r.get(0)?),
            None => None,
        })
    }

    /// Move rows of the pre-0.2 wide `statement_values` table into lines, columns and cells.
    fn split_statement_values(&self) -> Result<()> {
        self.atomic(|| {
            self.conn.execute_batch(
                "INSERT INTO statement_lines(statement_id, role, kind, row_order, label, label_class, \
                     is_abstract, footnote) \
                 SELECT DISTINCT statement_id, role, kind, row_order, label, label_class, is_abstract, footnote \
                 FROM statement_values_v1 ORDER BY statement_id, role, row_order; \
                 INSERT OR IGNORE INTO statement_columns \
                 SELECT DISTINCT statement_id, COALESCE(role, ''), column_key, column_label, is_current \
                 FROM statement_values_v1 WHERE column_key IS NOT NULL; \
                 CREATE TEMP TABLE line_map AS SELECT line_id, statement_id, role, row_order, label FROM statement_lines; \
                 CREATE INDEX temp.line_map_key ON line_map(statement_id, role, row_order, label); \
                 INSERT OR IGNORE INTO statement_cells \
                 SELECT m.line_id, v.column_key, v.value, v.raw_text FROM statement_values_v1 v \
                 JOIN line_map m ON m.statement_id = v.statement_id AND m.role IS v.role \
                  AND m.row_order IS v.row_order AND m.label IS v.label \
                 WHERE v.column_key IS NOT NULL; \
                 DROP TABLE temp.line_map; \
                 DROP TABLE statement_values_v1;",
            )?;
            Ok(())
        })
    }

    fn columns(&self, table: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let names = stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(names)
    }

    /// The underlying connection, for schema extensions and ad-hoc SQL.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Begin an explicit outer transaction (no-op when one is open). Bulk methods then nest
    /// as savepoints; finish with [`Store::commit`].
    pub fn begin(&self) -> Result<()> {
        if self.conn.is_autocommit() {
            self.conn.execute_batch("BEGIN")?;
        }
        Ok(())
    }

    /// Commit the outer transaction if one is open.
    pub fn commit(&self) -> Result<()> {
        if !self.conn.is_autocommit() {
            self.conn.execute_batch("COMMIT")?;
        }
        Ok(())
    }

    /// Run a bulk load of about `incoming` statements in `f`, doing once at the end the
    /// work SQLite would otherwise repeat for every chunk.
    ///
    /// Automatic WAL checkpoints are off while `f` runs and one checkpoint follows it:
    /// a bulk load writes the same pages again and again, and checkpointing every 1000
    /// pages copies them into the database each time.
    ///
    /// When `incoming` is at least the number of statements already stored, the
    /// `statement_lines_label` index is dropped for the load and built again afterwards:
    /// labels arrive in no order, so keeping the index up to date costs a random B-tree
    /// insert per line, while building it once sorts them. A smaller load into a large
    /// database keeps the index, since rebuilding it would cost more than the inserts.
    /// The index is built again and the checkpoint setting restored even when `f` fails or
    /// panics, and opening a store creates the index if a crash left it missing, so queries
    /// never stay without it. Another process that opens the database during the load also
    /// creates it again (the schema runs on every open), which only costs speed.
    pub fn bulk_load<T>(&self, incoming: usize, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let stored: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(statement_id), 0) FROM statements",
            [],
            |r| r.get(0),
        )?;
        let autocheckpoint: i64 = self
            .conn
            .query_row("PRAGMA wal_autocheckpoint", [], |r| r.get(0))?;
        let mut guard = BulkLoadGuard {
            store: self,
            autocheckpoint,
            rebuild_label_index: i64::try_from(incoming).unwrap_or(i64::MAX) >= stored,
            armed: true,
        };
        self.conn.pragma_update(None, "wal_autocheckpoint", 0)?;
        if guard.rebuild_label_index {
            self.conn
                .execute_batch("DROP INDEX IF EXISTS statement_lines_label")?;
        }
        let result = f();
        guard.armed = false;
        let restored = guard.restore();
        let value = result?;
        restored?;
        self.conn
            .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))?;
        Ok(value)
    }

    /// Run `f` atomically in a savepoint (nests inside an outer transaction).
    fn atomic<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        self.conn.execute_batch("SAVEPOINT kapetl_sp")?;
        match f() {
            Ok(v) => {
                self.conn.execute_batch("RELEASE kapetl_sp")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self
                    .conn
                    .execute_batch("ROLLBACK TO kapetl_sp; RELEASE kapetl_sp");
                Err(e)
            }
        }
    }

    // State ---------------------------------------------------------------

    /// Value stored for `key` in `etl_state`.
    pub fn get_state(&self, key: &str) -> Result<Option<String>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT value FROM etl_state WHERE key = ?")?;
        let mut rows = stmt.query([key])?;
        Ok(match rows.next()? {
            Some(r) => r.get::<_, Option<String>>(0)?,
            None => None,
        })
    }

    /// Like [`Store::get_state`] with a default.
    pub fn get_state_or(&self, key: &str, default: &str) -> Result<String> {
        Ok(self.get_state(key)?.unwrap_or_else(|| default.to_string()))
    }

    /// Upsert a state value (stored as text).
    pub fn set_state(&self, key: &str, value: impl std::fmt::Display) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO etl_state(key, value, updated_at) VALUES (?, ?, ?) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            )?
            .execute(params![key, value.to_string(), now()])?;
        Ok(())
    }

    /// Record the start of a job; returns the run id.
    pub fn start_run(&self, job: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO etl_runs(job, started_at, status) VALUES (?, ?, 'running')",
            params![job, now()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Close a run started with [`Store::start_run`].
    pub fn finish_run(
        &self,
        run_id: i64,
        status: &str,
        rows: i64,
        requests: i64,
        message: Option<&str>,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE etl_runs SET finished_at = ?, status = ?, rows = ?, requests = ?, message = ? \
             WHERE run_id = ?",
            params![now(), status, rows, requests, message, run_id],
        )?;
        Ok(())
    }

    // Reference data ------------------------------------------------------

    /// Store one company/items list. The companies row keeps the most relevant membership:
    /// active, then listed (IGS), then shares traded. Every membership goes to `memberships`.
    pub fn upsert_companies(
        &self,
        rows: &[Value],
        member_type: &str,
        state: &str,
    ) -> Result<usize> {
        let stamp = now();
        self.atomic(|| {
            let mut ins = self.conn.prepare_cached(
                "INSERT INTO companies(mkk_member_oid, kap_member_oid, title, stock_code, member_type, \
                 state, city, auditor, raw, updated_at, shares_traded, kap_types, priority) \
                 VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(mkk_member_oid) DO UPDATE SET \
                 kap_member_oid=excluded.kap_member_oid, title=excluded.title, \
                 stock_code=COALESCE(excluded.stock_code, stock_code), \
                 member_type=excluded.member_type, state=excluded.state, city=excluded.city, \
                 auditor=excluded.auditor, raw=excluded.raw, updated_at=excluded.updated_at, \
                 shares_traded=excluded.shares_traded, kap_types=excluded.kap_types, \
                 priority=excluded.priority \
                 WHERE excluded.priority >= COALESCE(companies.priority, -1)",
            )?;
            let mut mem = self
                .conn
                .prepare_cached("INSERT OR REPLACE INTO memberships VALUES (?,?,?,?,?,?,?,?,?)")?;
            let default_type = Value::String(member_type.to_string());
            let default_state = Value::String(state.to_string());
            let mut count = 0;
            for r in rows {
                let oid = &r["mkkMemberOid"];
                if !truthy(oid) {
                    continue;
                }
                let kap_type = or(&r["kapMemberType"], &default_type);
                let kap_state = or(&r["kapMemberState"], &default_state);
                let traded = i64::from(py_str(&r["payIslemDurumu"]) == "1");
                let priority = i64::from(kap_state.as_str() == Some("A")) * 4
                    + i64::from(kap_type.as_str() == Some("IGS")) * 2
                    + traded;
                ins.execute(params![
                    P(oid),
                    P(&r["kapMemberOid"]),
                    P(&r["kapMemberTitle"]),
                    P(&r["stockCode"]),
                    P(kap_type),
                    P(kap_state),
                    P(&r["cityName"]),
                    P(&r["relatedMemberTitle"]),
                    json_text(r),
                    stamp,
                    traded,
                    P(&r["kapTypes"]),
                    priority
                ])?;
                count += 1;
                if truthy(&r["kapMemberOid"]) {
                    mem.execute(params![
                        P(&r["kapMemberOid"]),
                        P(oid),
                        member_type,
                        P(kap_type),
                        P(kap_state),
                        traded,
                        P(&r["kapTypes"]),
                        P(&r["kapMemberTitle"]),
                        P(&r["stockCode"])
                    ])?;
                }
            }
            Ok(count)
        })
    }

    /// Replace the sector tree. `pairs`: (main_sector, sector or None) in page order.
    pub fn replace_sector_tree(&self, pairs: &[(String, Option<String>)]) -> Result<usize> {
        if pairs.is_empty() {
            return Ok(0);
        }
        self.atomic(|| {
            self.conn.execute("DELETE FROM sector_tree", [])?;
            let mut ins = self
                .conn
                .prepare_cached("INSERT OR REPLACE INTO sector_tree VALUES (?,?,?)")?;
            for (position, (main, sector)) in pairs.iter().enumerate() {
                match sector {
                    Some(s) => ins.execute(params![s, main, i64::try_from(position + 1)?])?,
                    None => {
                        ins.execute(params![main, None::<&str>, i64::try_from(position + 1)?])?
                    }
                };
            }
            Ok(pairs.len())
        })
    }

    /// Upsert investment funds.
    pub fn upsert_funds(&self, rows: &[Value]) -> Result<usize> {
        let stamp = now();
        self.atomic(|| {
            let mut ins = self.conn.prepare_cached(
                "INSERT INTO funds VALUES (?,?,?,?,?,?,?,?,?,?) ON CONFLICT(fund_oid) DO UPDATE SET \
                 code=excluded.code, name=excluded.name, fund_type=excluded.fund_type, \
                 fund_class=excluded.fund_class, state=excluded.state, \
                 founder_oid=excluded.founder_oid, founder_title=excluded.founder_title, \
                 raw=excluded.raw, updated_at=excluded.updated_at",
            )?;
            let mut count = 0;
            for r in rows.iter().filter(|r| truthy(&r["fundOid"])) {
                ins.execute(params![
                    P(&r["fundOid"]),
                    P(&r["fundCode"]),
                    P(&r["fundName"]),
                    P(&r["fundType"]),
                    P(&r["fundClass"]),
                    P(&r["fundState"]),
                    P(&r["mkkMemberOid"]),
                    P(&r["title"]),
                    json_text(r),
                    stamp
                ])?;
                count += 1;
            }
            Ok(count)
        })
    }

    /// Replace one scheme's (indices, sectors, markets) membership list.
    pub fn replace_groups(&self, scheme: &str, members: &[GroupMember]) -> Result<usize> {
        self.atomic(|| {
            self.conn
                .execute("DELETE FROM company_groups WHERE scheme = ?", [scheme])?;
            let mut ins = self
                .conn
                .prepare_cached("INSERT OR REPLACE INTO company_groups VALUES (?,?,?,?,?)")?;
            for (group, position, code, title) in members {
                ins.execute(params![scheme, group, position, code, title])?;
            }
            Ok(members.len())
        })
    }

    /// Upsert disclosure subjects.
    pub fn upsert_subjects(&self, rows: &[Value], for_company: bool) -> Result<usize> {
        self.atomic(|| {
            let mut ins = self
                .conn
                .prepare_cached("INSERT OR REPLACE INTO subjects VALUES (?,?,?,?)")?;
            let mut count = 0;
            for r in rows.iter().filter(|r| truthy(&r["subjectOid"])) {
                ins.execute(params![
                    P(&r["subjectOid"]),
                    i64::from(for_company),
                    P(&r["disclosureClass"]),
                    P(&r["subject"])
                ])?;
                count += 1;
            }
            Ok(count)
        })
    }

    /// Upsert the XBRL statement item list of a sector.
    pub fn upsert_statement_items(&self, rows: &[Value], sector: &str) -> Result<usize> {
        self.atomic(|| {
            let mut ins = self
                .conn
                .prepare_cached("INSERT OR REPLACE INTO statement_items VALUES (?,?,?)")?;
            let mut count = 0;
            for r in rows.iter().filter(|r| truthy(&r["itemId"])) {
                ins.execute(params![sector, P(&r["itemId"]), P(&r["websiteLabel"])])?;
                count += 1;
            }
            Ok(count)
        })
    }

    // Disclosures ---------------------------------------------------------

    /// Upsert disclosure list rows (`{"disclosureBasic": .., "disclosureDetail": ..}`);
    /// rows without a disclosureIndex are skipped.
    pub fn upsert_disclosures(&self, rows: &[Value]) -> Result<usize> {
        self.atomic(|| {
            let mut ins = self.conn.prepare_cached(
                "INSERT INTO disclosures VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,NULL) \
                 ON CONFLICT(disclosure_index) DO UPDATE SET \
                 disclosure_id=excluded.disclosure_id, publish_time=excluded.publish_time, \
                 mkk_member_oid=COALESCE(excluded.mkk_member_oid, mkk_member_oid), \
                 stock_code=excluded.stock_code, company_title=excluded.company_title, \
                 title=excluded.title, summary=excluded.summary, \
                 disclosure_class=excluded.disclosure_class, disclosure_type=excluded.disclosure_type, \
                 disclosure_category=excluded.disclosure_category, year=excluded.year, \
                 period=excluded.period, fund_type=excluded.fund_type, \
                 fund_oid=COALESCE(excluded.fund_oid, fund_oid), \
                 member_type=COALESCE(excluded.member_type, member_type), \
                 is_late=excluded.is_late, is_blocked=excluded.is_blocked, \
                 attachment_count=excluded.attachment_count, \
                 related_disclosure_index=COALESCE(excluded.related_disclosure_index, related_disclosure_index), \
                 raw=excluded.raw",
            )?;
            let mut count = 0;
            for row in rows {
                let basic = &row["disclosureBasic"];
                let detail = &row["disclosureDetail"];
                if !truthy(&basic["disclosureIndex"]) {
                    continue;
                }
                let Some(index) = py_int(&basic["disclosureIndex"]) else { continue };
                ins.execute(params![
                    index,
                    P(&basic["disclosureId"]),
                    kap_datetime_value(&basic["publishDate"]),
                    P(&basic["mkkMemberOid"]),
                    P(&basic["stockCode"]),
                    P(&basic["companyTitle"]),
                    P(&basic["title"]),
                    P(&basic["summary"]),
                    P(&basic["disclosureClass"]),
                    P(&basic["disclosureType"]),
                    P(&basic["disclosureCategory"]),
                    py_int(&basic["year"]),
                    P(or(&basic["donem"], &basic["period"])),
                    P(&basic["fundType"]),
                    P(&detail["fundOid"]),
                    P(or(&detail["memberType"], &basic["senderType"])),
                    py_bool(&basic["isLate"]),
                    py_bool(&basic["isBlocked"]),
                    py_int(&basic["attachmentCount"]),
                    py_int(&detail["relatedDisclosureIndex"]),
                    json_text(row)
                ])?;
                count += 1;
            }
            Ok(count)
        })
    }

    /// Store one attachment-detail response: metadata, body, attachment list and FTS row.
    /// Returns the disclosure index.
    pub fn store_detail(&self, detail: &Value) -> Result<i64> {
        let disclosure = &detail["disclosure"];
        let Some(index) = py_int(&disclosure["disclosureBasic"]["disclosureIndex"]) else {
            bail!("detail response has no disclosureIndex");
        };
        self.atomic(|| {
            self.upsert_disclosures(std::slice::from_ref(disclosure))?;
            let markup = detail["disclosureBody"]
                .as_array()
                .map(|parts| parts.iter().filter(|p| truthy(p)).map(py_str).collect::<Vec<_>>().join("\n"))
                .unwrap_or_default();
            let text = html_text(&markup);
            self.conn
                .prepare_cached("INSERT OR REPLACE INTO disclosure_bodies VALUES (?,?,?)")?
                .execute(params![index, markup, text])?;
            if let Some(items) = detail["attachments"].as_array() {
                let mut ins = self.conn.prepare_cached(
                    "INSERT INTO attachments(obj_id, disclosure_index, file_name, file_extension) \
                     VALUES (?,?,?,?) ON CONFLICT(obj_id) DO UPDATE SET \
                     disclosure_index=excluded.disclosure_index, file_name=excluded.file_name, \
                     file_extension=excluded.file_extension",
                )?;
                for item in items {
                    ins.execute(params![P(&item["objId"]), index, P(&item["fileName"]), P(&item["fileExtension"])])?;
                }
            }
            if self.has_fts {
                let basic = &disclosure["disclosureBasic"];
                self.conn.prepare_cached("DELETE FROM disclosure_search WHERE rowid = ?")?.execute([index])?;
                self.conn
                    .prepare_cached("INSERT INTO disclosure_search(rowid, title, summary, text) VALUES (?,?,?,?)")?
                    .execute(params![index, P(&basic["title"]), P(&basic["summary"]), text])?;
            }
            self.conn
                .prepare_cached("UPDATE disclosures SET detail_loaded_at = ? WHERE disclosure_index = ?")?
                .execute(params![now(), index])?;
            Ok(index)
        })
    }

    /// Store what the document layer found in one attachment (`result` is the analysis dict:
    /// kind, pages, has_text, scanned, needs_ocr, report_type, text_method, text, fields,
    /// confidence, errors) and refresh the disclosure's FTS row with the attachment text.
    pub fn store_document(
        &self,
        obj_id: &str,
        disclosure_index: i64,
        result: &Value,
    ) -> Result<()> {
        self.atomic(|| {
            let empty_obj = Value::Object(Default::default());
            let empty_arr = Value::Array(vec![]);
            let null = Value::Null;
            let text = &result["text"];
            self.conn
                .prepare_cached("INSERT OR REPLACE INTO documents VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?
                .execute(params![
                    obj_id,
                    disclosure_index,
                    P(&result["kind"]),
                    P(&result["pages"]),
                    py_bool(&result["has_text"]),
                    py_bool(&result["scanned"]),
                    py_bool(&result["needs_ocr"]),
                    P(&result["report_type"]),
                    P(&result["text_method"]),
                    if truthy(text) { P(text) } else { P(&null) },
                    json_text(or(&result["fields"], &empty_obj)),
                    P(&result["confidence"]),
                    json_text(or(&result["errors"], &empty_arr)),
                    now()
                ])?;
            if self.has_fts && truthy(text) {
                // make attachment text searchable next to the disclosure body
                let head: (Option<String>, Option<String>) = self
                    .conn
                    .prepare_cached("SELECT title, summary FROM disclosures WHERE disclosure_index = ?")?
                    .query_row([disclosure_index], |r| Ok((r.get(0)?, r.get(1)?)))
                    .unwrap_or((None, None));
                let body: Option<String> = self
                    .conn
                    .prepare_cached("SELECT text FROM disclosure_bodies WHERE disclosure_index = ?")?
                    .query_row([disclosure_index], |r| r.get(0))
                    .unwrap_or(None);
                let mut texts = vec![body.unwrap_or_default()];
                {
                    let mut stmt = self.conn.prepare_cached(
                        "SELECT text FROM documents WHERE disclosure_index = ? AND text IS NOT NULL",
                    )?;
                    let rows = stmt.query_map([disclosure_index], |r| r.get::<_, String>(0))?;
                    for t in rows {
                        texts.push(t?);
                    }
                }
                self.conn
                    .prepare_cached("DELETE FROM disclosure_search WHERE rowid = ?")?
                    .execute([disclosure_index])?;
                self.conn
                    .prepare_cached("INSERT INTO disclosure_search(rowid, title, summary, text) VALUES (?,?,?,?)")?
                    .execute(params![disclosure_index, head.0, head.1, texts.join("\n")])?;
            }
            Ok(())
        })
    }

    /// Remember where an attachment was saved.
    pub fn set_attachment_path(&self, obj_id: &str, path: &str) -> Result<()> {
        self.conn
            .prepare_cached("UPDATE attachments SET local_path = ? WHERE obj_id = ?")?
            .execute(params![path, obj_id])?;
        Ok(())
    }

    // Financial statements ------------------------------------------------

    /// Whether a statement for this disclosure is already stored.
    pub fn has_statement(&self, disclosure_index: i64) -> Result<bool> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT 1 FROM statements WHERE disclosure_index = ?")?;
        Ok(stmt.exists([disclosure_index])?)
    }

    /// mkkMemberOid for a stock code as written in archives (`"TAE-TRBNK"`).
    pub fn member_for_code(&self, code: Option<&str>) -> Result<Option<String>> {
        let mut guard = self.code_map.borrow_mut();
        if guard.is_none() {
            let mut map = HashMap::new();
            let mut stmt = self.conn.prepare(
                "SELECT mkk_member_oid, stock_code FROM companies ORDER BY member_type = 'IGS', state = 'A'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let oid: Option<String> = r.get(0)?;
                let codes: Option<String> = r.get(1)?;
                let Some(oid) = oid else { continue };
                for one in code_parts(codes.as_deref().unwrap_or(""), false) {
                    map.insert(one.to_uppercase(), oid.clone());
                }
            }
            *guard = Some(map);
        }
        let map = guard.as_ref().unwrap();
        Ok(code_parts(code.unwrap_or(""), true)
            .find_map(|one| map.get(&one.to_uppercase()).cloned()))
    }

    /// Fill `statements.mkk_member_oid` where it is missing; returns how many rows were unlinked.
    pub fn link_statements(&self) -> Result<usize> {
        *self.code_map.borrow_mut() = None;
        let rows: Vec<(i64, Option<String>)> = {
            let mut stmt = self.conn.prepare(
                "SELECT statement_id, stock_code FROM statements WHERE mkk_member_oid IS NULL",
            )?;
            let v = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            v
        };
        self.atomic(|| {
            let mut upd = self.conn.prepare_cached(
                "UPDATE statements SET mkk_member_oid = ? WHERE statement_id = ?",
            )?;
            for (id, code) in &rows {
                if let Some(oid) = self.member_for_code(code.as_deref())? {
                    upd.execute(params![oid, id])?;
                }
            }
            Ok(rows.len())
        })
    }

    /// Replace the statement of one disclosure; returns the number of value rows stored.
    /// `is_current` is derived from the column label ("Cari Dönem" = 1, "Önceki Dönem" = 0).
    #[allow(
        clippy::too_many_arguments,
        reason = "mirrors the command's options one to one"
    )]
    pub fn store_statement(
        &self,
        disclosure_index: i64,
        stock_code: Option<&str>,
        year: Option<i64>,
        period: Option<i64>,
        parsed: &ParsedStatement,
        source: &str,
        member_oid: Option<&str>,
    ) -> Result<usize> {
        let statement = StatementToStore {
            disclosure_index,
            stock_code,
            year,
            period,
            parsed,
        };
        self.store_statements(&[statement], source, member_oid)
    }

    /// [`Store::store_statement`] for many statements in one savepoint: all are stored or none.
    ///
    /// Much faster than one call per statement inside an outer transaction, where every
    /// statement's savepoint makes SQLite copy each page it touches into a statement journal.
    /// Call it outside [`Store::begin`] so that its savepoint is the outermost one.
    pub fn store_statements(
        &self,
        statements: &[StatementToStore<'_>],
        source: &str,
        member_oid: Option<&str>,
    ) -> Result<usize> {
        self.atomic(|| {
            let mut count = 0;
            for s in statements {
                count += self.insert_statement(s, source, member_oid)?;
            }
            Ok(count)
        })
    }

    fn insert_statement(
        &self,
        statement: &StatementToStore<'_>,
        source: &str,
        member_oid: Option<&str>,
    ) -> Result<usize> {
        let StatementToStore {
            disclosure_index,
            stock_code,
            year,
            period,
            parsed,
        } = *statement;
        let meta = &parsed.meta;
        let member_oid = match member_oid.filter(|s| !s.is_empty()) {
            Some(m) => Some(m.to_string()),
            None => self.member_for_code(stock_code)?,
        };
        {
            self.delete_statement(disclosure_index)?;
            self.conn
                .prepare_cached(
                    "INSERT INTO statements(disclosure_index, stock_code, company_title, year, period, \
                     mkk_member_oid, publish_time, disclosure_type, consolidation, currency, scale, \
                     source, loaded_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
                )?
                .execute(params![
                    disclosure_index,
                    stock_code,
                    meta.company_title,
                    meta.year.filter(|y| *y != 0).or(year),
                    meta.period.filter(|p| *p != 0).or(period),
                    member_oid,
                    meta.publish_time,
                    meta.disclosure_type,
                    meta.consolidation,
                    meta.currency,
                    meta.scale,
                    source,
                    now()
                ])?;
            let statement_id = self.conn.last_insert_rowid();
            let mut line_ins = self.conn.prepare_cached(
                "INSERT INTO statement_lines(statement_id, role, kind, row_order, label, label_class, \
                 is_abstract, footnote) VALUES (?,?,?,?,?,?,?,?)",
            )?;
            let mut column_ins = self
                .conn
                .prepare_cached("INSERT OR IGNORE INTO statement_columns VALUES (?,?,?,?,?)")?;
            let mut cell_ins = self
                .conn
                .prepare_cached("INSERT OR REPLACE INTO statement_cells VALUES (?,?,?,?)")?;
            let mut seen_columns: rustc_hash::FxHashSet<(&str, &str)> =
                rustc_hash::FxHashSet::default();
            let mut count = 0;
            for row in &parsed.rows {
                if row.values.is_empty() {
                    continue; // a line without cells had no row in the wide table either
                }
                line_ins.execute(params![
                    statement_id,
                    row.role,
                    row.kind,
                    row.order,
                    row.label,
                    row.label_class,
                    i64::from(row.is_abstract),
                    row.footnote
                ])?;
                let line_id = self.conn.last_insert_rowid();
                for value in &row.values {
                    if seen_columns.insert((row.role.as_str(), value.column.as_str())) {
                        column_ins.execute(params![
                            statement_id,
                            row.role,
                            value.column,
                            value.column_label,
                            is_current(value.column_label.as_deref())
                        ])?;
                    }
                    cell_ins.execute(params![line_id, value.column, value.value, value.text])?;
                    count += 1;
                }
            }
            Ok(count)
        }
    }

    /// Remove one disclosure's statement with its lines, columns and cells.
    pub fn delete_statement(&self, disclosure_index: i64) -> Result<()> {
        let id: Option<i64> = self
            .conn
            .prepare_cached("SELECT statement_id FROM statements WHERE disclosure_index = ?")?
            .query_row([disclosure_index], |r| r.get(0))
            .optional()?;
        if let Some(id) = id {
            self.conn
                .prepare_cached(
                    "DELETE FROM statement_cells WHERE line_id IN \
                     (SELECT line_id FROM statement_lines WHERE statement_id = ?)",
                )?
                .execute([id])?;
            self.conn
                .prepare_cached("DELETE FROM statement_lines WHERE statement_id = ?")?
                .execute([id])?;
            self.conn
                .prepare_cached("DELETE FROM statement_columns WHERE statement_id = ?")?
                .execute([id])?;
            self.conn
                .prepare_cached("DELETE FROM statements WHERE statement_id = ?")?
                .execute([id])?;
        }
        Ok(())
    }

    /// Store compareItems cells. `member_oids` maps company title to mkkMemberOid.
    pub fn upsert_item_values(
        &self,
        records: &[ItemRecord],
        sector: &str,
        member_oids: &HashMap<String, String>,
    ) -> Result<usize> {
        self.atomic(|| {
            let mut ins = self.conn.prepare_cached(
                "INSERT OR REPLACE INTO item_values VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            )?;
            for r in records {
                let item_id = r
                    .item_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&r.item_label);
                ins.execute(params![
                    r.disclosure_index,
                    item_id,
                    sector,
                    member_oids.get(&r.company_title),
                    r.company_title,
                    r.year,
                    r.period,
                    r.publish_time,
                    r.consolidation,
                    r.currency,
                    r.scale,
                    r.layout,
                    r.item_label,
                    r.value
                ])?;
            }
            Ok(records.len())
        })
    }

    // Calendars -----------------------------------------------------------

    /// Company rows carry kapTitle/ruleTypeTerm; fund rows fundName/fundCode/ruleType.
    pub fn upsert_expected(&self, rows: &[Value], scope: &str) -> Result<usize> {
        self.atomic(|| {
            let mut ins = self.conn.prepare_cached(
                "INSERT OR REPLACE INTO expected_filings VALUES (?,?,?,?,?,?,?,?,?,?,?)",
            )?;
            let empty = Value::String(String::new());
            for r in rows {
                let year = if truthy(&r["year"]) {
                    py_str(&r["year"])
                } else {
                    String::new()
                };
                ins.execute(params![
                    scope,
                    P(or(&r["kapTitle"], or(&r["fundName"], &empty))),
                    P(or(&r["stockCode"], &r["fundCode"])),
                    P(or(&r["subject"], &empty)),
                    P(or(&r["ruleTypeTerm"], or(&r["ruleType"], &empty))),
                    year,
                    kap_datetime_value(&r["startDate"]).unwrap_or_default(),
                    kap_datetime_value(&r["endDate"]),
                    P(&r["ruleOid"]),
                    P(&r["taxonomyOid"]),
                    json_text(r)
                ])?;
            }
            Ok(rows.len())
        })
    }

    /// Store corporate-action calendar days.
    pub fn upsert_ca(&self, days: &[Value]) -> Result<usize> {
        self.atomic(|| {
            let mut ins = self
                .conn
                .prepare_cached("INSERT OR REPLACE INTO ca_events VALUES (?,?,?,?)")?;
            let mut count = 0;
            for day in days {
                let date = day["date"].as_str().unwrap_or("").replace('/', "-");
                for kind in CA_TYPES {
                    let event = &day[kind];
                    if !truthy(event) {
                        continue;
                    }
                    let titles = event["companies"].as_array();
                    let Some(indices) = event["disclosureIndex"].as_array() else {
                        continue;
                    };
                    for (pos, index) in indices.iter().enumerate() {
                        let title = titles.and_then(|t| t.get(pos));
                        let Some(index) = py_int(index) else {
                            bail!("bad disclosureIndex in {kind}")
                        };
                        ins.execute(params![date, kind, index, title.map(P)])?;
                        count += 1;
                    }
                }
            }
            Ok(count)
        })
    }

    // Queries -------------------------------------------------------------

    /// Run SQL and return every row as a column-ordered JSON object (blobs become hex strings).
    pub fn query(&self, sql: &str, params: &[&dyn ToSql]) -> Result<Vec<Row>> {
        let mut stmt = self.conn.prepare_cached(sql)?;
        let columns: Vec<String> = stmt.column_names().map(|s| s.to_string()).collect();
        let mut rows = stmt.query(params)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let mut map = Row::with_capacity(columns.len());
            for (i, name) in columns.iter().enumerate() {
                use rusqlite::types::ValueRef as V;
                let v = match r.get_ref(i)? {
                    V::Null => Value::Null,
                    V::Integer(n) => Value::from(n),
                    V::Real(f) => serde_json::Number::from_f64(f)
                        .map(Value::Number)
                        .unwrap_or(Value::Null),
                    V::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
                    V::Blob(b) => Value::String(b.iter().map(|x| format!("{x:02x}")).collect()),
                };
                map.insert(name.clone(), v);
            }
            out.push(map);
        }
        Ok(out)
    }

    /// Row count of every data table, in a fixed order.
    pub fn counts(&self) -> Result<Vec<(&'static str, i64)>> {
        TABLES
            .iter()
            .map(|t| {
                Ok((
                    *t,
                    self.conn
                        .query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))?,
                ))
            })
            .collect()
    }

    /// Row count of one table (see [`Store::counts`] for names).
    pub fn count(&self, table: &str) -> Result<i64> {
        if !TABLES.contains(&table) {
            bail!("unknown table {table}");
        }
        Ok(self
            .conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
    }
}
