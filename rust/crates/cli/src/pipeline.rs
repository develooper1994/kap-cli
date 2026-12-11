//! ETL jobs: pull from KAP with [`kapetl_net::api`], load into [`Store`].
//!
//! Each job is safe to re-run. Incremental jobs keep a watermark in `etl_state` and start a
//! little before it, because KAP may add late rows to a day.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use jiff::civil::Date;
use jiff::ToSpan;
use rayon::prelude::*;
use serde_json::{json, Value};

use kapetl_net::api::{self, DisclosureFilter, ExpectedCompany, ExpectedFund};
use kapetl_net::{KapClient, KapError};
use kapetl_parse::{parse_group_list, parse_item_export, parse_sector_tree, StatementArchive};
use kapetl_store::{StatementToStore, Store};

pub const DISCLOSURE_START: Date = jiff::civil::date(2009, 1, 1);
pub const OVERLAP_DAYS: i64 = 2;
pub const REFERENCE_MAX_AGE_DAYS: i64 = 7;
/// Wait before each per-company archive; KAP rate limits these.
pub const COMPANY_ARCHIVE_PAUSE: Duration = Duration::from_secs(2);
/// Statements parsed in parallel per write transaction.
const PARSE_CHUNK: usize = 96;

pub fn today() -> Date {
    jiff::ZonedDateTime::now().date()
}

pub fn parse_date(text: &str) -> Result<Date> {
    let head: String = text.chars().take(10).collect();
    Date::strptime("%Y-%m-%d", &head)
        .with_context(|| format!("'{text}' is not a date (YYYY-MM-DD)"))
}

fn period_end(year: i64, period: i64) -> Date {
    kap_period(year, period)
        .ok()
        .and_then(|(y, p)| api::period_end(y, p))
        .unwrap_or(Date::MAX)
}

/// A row or request count as stored in `etl_runs` (saturates; no real count comes near).
fn count<N: TryInto<i64>>(n: N) -> i64 {
    n.try_into().unwrap_or(i64::MAX)
}

/// A year and period as KAP's API takes them. `names::years` and `names::periods` keep both
/// in range, so this fails only for values that did not come through them.
pub fn kap_period(year: i64, period: i64) -> Result<(i32, u32)> {
    Ok((kap_year(year)?, kap_period_number(period)?))
}

fn kap_year(year: i64) -> Result<i32> {
    i32::try_from(year).with_context(|| format!("year {year} is out of range"))
}

fn kap_period_number(period: i64) -> Result<u32> {
    u32::try_from(period).with_context(|| format!("period {period} is out of range"))
}

/// True when `error` (anywhere in the chain) is a KAP block (403/429 or a challenge page).
pub fn is_blocked(error: &anyhow::Error) -> bool {
    error
        .chain()
        .any(|e| e.downcast_ref::<KapError>().is_some_and(|k| k.blocked))
}

/// What to do about `error`, for the most common failures: the site limiting requests, no
/// network, and a database that another program is writing to. `None` when there is no advice.
pub fn hint(error: &anyhow::Error) -> Option<&'static str> {
    for e in error.chain() {
        if let Some(k) = e.downcast_ref::<KapError>() {
            if k.blocked {
                return Some(
                    "Wait a while and run the same command again; finished parts are kept.",
                );
            }
            if k.status.is_none() && k.message.starts_with("Could not reach KAP") {
                return Some(
                    "Check the internet connection (and HTTPS_PROXY, if you use a proxy), then run the same command again; finished parts are kept.",
                );
            }
        }
        if let Some(rusqlite::Error::SqliteFailure(f, _)) = e.downcast_ref::<rusqlite::Error>() {
            if matches!(
                f.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            ) {
                return Some(
                    "Another program (perhaps another kapetl) is writing to this database. Wait for it to finish, or give a different file with --db.",
                );
            }
        }
    }
    None
}

fn rows_of(value: Value) -> Vec<Value> {
    match value {
        Value::Array(rows) => rows,
        Value::Null => Vec::new(),
        other => vec![other],
    }
}

fn str_list(items: &[String]) -> Vec<&str> {
    items.iter().map(String::as_str).collect()
}

enum DisclosureScan {
    Forward,
    Backfill,
}

pub type Log = Box<dyn Fn(&str) + Send + Sync>;

pub fn stderr_log() -> Log {
    Box::new(|m| eprintln!("{m}"))
}

pub struct Pipeline<'a> {
    pub store: &'a Store,
    client: Option<&'a KapClient>,
    pub log: Log,
    pub today: Date,
}

#[derive(Debug, Default, Clone)]
pub struct DetailFilter {
    pub limit: Option<usize>,
    pub disclosure_class: Option<String>,
    pub since: Option<Date>,
    pub member_oids: Option<Vec<String>>,
}

/// What a read command needs fresh before it reads (`--refresh`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    /// names of companies, funds, indices and sectors (`find`)
    Names,
    /// disclosures and new statements of companies (`company`, `financials`)
    Statements,
    /// disclosures of companies and funds (`news`)
    Disclosures,
    /// disclosures and their text (`search`)
    Texts,
    /// names, expected filings and corporate actions (`calendar`)
    Calendar,
}

#[derive(Debug, Default, Clone)]
pub struct AttachmentFilter {
    pub extensions: Vec<String>,
    pub limit: Option<usize>,
    pub since: Option<Date>,
    pub disclosure_class: Option<String>,
}

impl<'a> Pipeline<'a> {
    pub fn new(store: &'a Store, client: Option<&'a KapClient>, log: Log) -> Self {
        Pipeline {
            store,
            client,
            log,
            today: today(),
        }
    }

    fn log(&self, message: impl AsRef<str>) {
        (self.log)(message.as_ref());
    }

    pub fn client(&self) -> Result<&'a KapClient> {
        self.client
            .ok_or_else(|| anyhow!("this command works offline; no KAP client"))
    }

    fn requests(&self) -> i64 {
        self.client.map_or(0, |c| count(c.requests()))
    }

    /// Run a job and record it in `etl_runs`.
    fn run<T: Into<i64> + Copy>(&self, job: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let run_id = self.store.start_run(job)?;
        let before = self.requests();
        match f() {
            Ok(rows) => {
                self.store.commit()?;
                self.store
                    .finish_run(run_id, "ok", rows.into(), self.requests() - before, None)?;
                Ok(rows)
            }
            Err(error) => {
                let _ = self.store.commit();
                let _ = self.store.finish_run(
                    run_id,
                    "failed",
                    0,
                    self.requests() - before,
                    Some(&format!("{error:#}")),
                );
                Err(error)
            }
        }
    }

    // Reference ---------------------------------------------------------------

    /// Companies, funds, groups, sector tree, disclosure subjects and statement item lists.
    pub fn reference(&self) -> Result<i64> {
        self.run("reference", || self.reference_inner())
    }

    fn reference_inner(&self) -> Result<i64> {
        let client = self.client()?;
        let mut total = 0usize;
        for member_type in api::MEMBER_TYPES {
            for state in ["P", "A"] {
                // active last, so it wins ties
                let rows = rows_of(api::company_items(client, member_type, state)?);
                total += self.store.upsert_companies(&rows, member_type, state)?;
            }
        }
        for fund_type in api::FUND_TYPES {
            let founders: HashMap<String, Value> = rows_of(api::fund_founders(client, fund_type)?)
                .into_iter()
                .filter_map(|f| {
                    let oid = f.get("mkkMemberOid")?.as_str()?.to_string();
                    Some((oid, f.get("title").cloned().unwrap_or(Value::Null)))
                })
                .collect();
            for state in ["Y", "T"] {
                let mut rows = rows_of(api::fund_criteria(client, fund_type, state)?);
                for row in &mut rows {
                    if let Value::Object(map) = row {
                        if !map.contains_key("title") {
                            let founder = map
                                .get("mkkMemberOid")
                                .and_then(Value::as_str)
                                .and_then(|o| founders.get(o).cloned())
                                .unwrap_or(Value::Null);
                            map.insert("title".into(), founder);
                        }
                    }
                }
                total += self.store.upsert_funds(&rows)?;
            }
        }
        for kind in api::GROUP_LISTS {
            let (_, content) = api::group_list_export(client, kind)?;
            if !content.starts_with(b"PK") {
                self.log(format!(
                    "reference: {kind} list is not an XLSX file; skipped"
                ));
                continue;
            }
            total += self
                .store
                .replace_groups(kind, &parse_group_list(&content)?)?;
        }
        match api::sector_page(client) {
            Ok(page) => total += self.store.replace_sector_tree(&parse_sector_tree(&page))?,
            Err(e) => self.log(format!("reference: sector tree skipped: {e}")),
        }
        for company in [true, false] {
            let rows = rows_of(api::disclosure_subjects(client, "ALL", company)?);
            total += self.store.upsert_subjects(&rows, company)?;
        }
        for sector in api::STATEMENT_SECTORS {
            let rows = rows_of(api::statement_items(client, sector)?);
            total += self.store.upsert_statement_items(&rows, sector)?;
        }
        self.store.link_statements()?;
        self.store.set_state("reference.loaded_on", self.today)?;
        self.log(format!("reference: {total} rows"));
        Ok(count(total))
    }

    pub fn reference_if_stale(&self) -> Result<i64> {
        let loaded = self
            .store
            .get_state("reference.loaded_on")?
            .and_then(|s| parse_date(&s).ok());
        match loaded {
            Some(day) if i64::from((self.today - day).get_days()) < REFERENCE_MAX_AGE_DAYS => Ok(0),
            _ => self.reference(),
        }
    }

    // Disclosures ---------------------------------------------------------------

    pub(crate) fn stream_filter(name: &str) -> DisclosureFilter<'static> {
        const COMPANY_TYPES: [&str; 8] = ["IGS", "YK", "PYS", "BDK", "DK", "DCS", "KVH", "DDK"];
        if name == "companies" {
            DisclosureFilter {
                member_types: &COMPANY_TYPES,
                ..Default::default()
            }
        } else {
            DisclosureFilter {
                fund_types: Some(&api::FUND_TYPES),
                ..Default::default()
            }
        }
    }

    fn date_state(&self, key: &str) -> Result<Option<Date>> {
        Ok(self.store.get_state(key)?.and_then(|s| parse_date(&s).ok()))
    }

    /// Load one stream between two dates, at most 91 days per request.
    /// Backfill starts next to existing coverage so each successful window extends it
    /// contiguously, even when a later request fails. Backfill never moves `.until`.
    fn stream(
        &self,
        name: &str,
        mut first: Date,
        mut end: Date,
        scan: DisclosureScan,
    ) -> Result<i64> {
        let client = self.client()?;
        let filter = Self::stream_filter(name);
        let from_key = format!("disclosures.{name}.from");
        let until_key = format!("disclosures.{name}.until");
        let mut total = 0usize;
        while first <= end {
            let days = (api::MAX_LIST_DAYS - 1).min(i64::from((end - first).get_days()));
            let (start, stop) = match scan {
                DisclosureScan::Forward => (first, first + days.days()),
                DisclosureScan::Backfill => (end - days.days(), end),
            };
            let rows = rows_of(api::disclosure_list(client, start, stop, &filter)?);
            let count = self.store.upsert_disclosures(&rows)?;
            if self.date_state(&from_key)?.is_none_or(|c| start < c) {
                self.store.set_state(&from_key, start)?;
            }
            if matches!(scan, DisclosureScan::Forward)
                && self.date_state(&until_key)?.is_none_or(|m| stop > m)
            {
                self.store.set_state(&until_key, stop)?;
            }
            total += count;
            self.log(format!("disclosures/{name} {start}..{stop}: {count}"));
            match scan {
                DisclosureScan::Forward if stop < end => first = stop + 1.days(),
                DisclosureScan::Backfill if start > first => end = start - 1.days(),
                _ => break,
            }
        }
        Ok(count(total))
    }

    /// Disclosure metadata. Without `start` it continues from the watermark (or the last
    /// `initial_days` days).
    pub fn disclosures(
        &self,
        start: Option<Date>,
        end: Option<Date>,
        funds: bool,
        initial_days: i64,
    ) -> Result<i64> {
        self.run("disclosures", || {
            let end = end.unwrap_or(self.today);
            let earliest = DISCLOSURE_START;
            let mut total = 0;
            for name in if funds {
                &["companies", "funds"][..]
            } else {
                &["companies"][..]
            } {
                let first = match start {
                    Some(s) => s,
                    None => match self.date_state(&format!("disclosures.{name}.until"))? {
                        Some(mark) => mark - OVERLAP_DAYS.days(),
                        None => end - (initial_days - 1).days(),
                    },
                };
                total += self.stream(name, first.max(earliest), end, DisclosureScan::Forward)?;
            }
            Ok(total)
        })
    }

    /// Body text and attachment list for disclosures not loaded yet, newest first.
    pub fn details(&self, f: &DetailFilter) -> Result<i64> {
        self.run("details", || {
            let client = self.client()?;
            let mut sql = String::from("SELECT disclosure_index FROM disclosures WHERE detail_loaded_at IS NULL");
            let mut params: Vec<String> = Vec::new();
            if let Some(c) = &f.disclosure_class {
                sql += " AND disclosure_class = ?";
                params.push(c.clone());
            }
            if let Some(s) = f.since {
                sql += " AND publish_time >= ?";
                params.push(s.to_string());
            }
            if let Some(oids) = f.member_oids.as_ref().filter(|o| !o.is_empty()) {
                sql += &format!(" AND mkk_member_oid IN ({})", vec!["?"; oids.len()].join(","));
                params.extend(oids.iter().cloned());
            }
            sql += " ORDER BY publish_time DESC";
            if let Some(limit) = f.limit {
                sql += " LIMIT ?";
                params.push(limit.to_string());
            }
            let indexes: Vec<i64> = {
                let mut stmt = self.store.conn().prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| r.get(0))?;
                rows.collect::<Result<_, _>>()?
            };
            let mut done = 0i64;
            for (position, index) in indexes.iter().enumerate() {
                match api::disclosure_detail(client, *index) {
                    Ok(detail) => {
                        self.store.store_detail(&detail)?;
                        done += 1;
                    }
                    Err(e) if e.status == Some(500) => {
                        self.store.conn().execute(
                            "UPDATE disclosures SET detail_loaded_at = 'unavailable' WHERE disclosure_index = ?",
                            [index],
                        )?;
                    }
                    Err(e) => return Err(e.into()),
                }
                if (position + 1) % 25 == 0 {
                    self.log(format!("details: {}/{}", position + 1, indexes.len()));
                }
            }
            self.log(format!("details: {done} loaded"));
            Ok(done)
        })
    }

    /// Download attachment files listed by `details` into `directory`.
    pub fn attachments(&self, directory: &Path, f: &AttachmentFilter) -> Result<i64> {
        self.run("attachments", || {
            let client = self.client()?;
            let mut sql = String::from(
                "SELECT a.obj_id, a.disclosure_index, a.file_name FROM attachments a \
                 JOIN disclosures d USING (disclosure_index) WHERE a.local_path IS NULL",
            );
            let mut params: Vec<String> = Vec::new();
            if !f.extensions.is_empty() {
                sql += &format!(
                    " AND lower(a.file_extension) IN ({})",
                    vec!["?"; f.extensions.len()].join(",")
                );
                params.extend(
                    f.extensions
                        .iter()
                        .map(|e| e.trim_start_matches('.').to_lowercase()),
                );
            }
            if let Some(s) = f.since {
                sql += " AND d.publish_time >= ?";
                params.push(s.to_string());
            }
            if let Some(c) = &f.disclosure_class {
                sql += " AND d.disclosure_class = ?";
                params.push(c.clone());
            }
            sql += " ORDER BY d.publish_time DESC";
            if let Some(limit) = f.limit {
                sql += &format!(" LIMIT {limit}");
            }
            let rows: Vec<(String, i64, Option<String>)> = {
                let mut stmt = self.store.conn().prepare(&sql)?;
                let it = stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
                it.collect::<Result<_, _>>()?
            };
            let mut done = 0i64;
            for (obj_id, index, file_name) in rows {
                let path = attachment_path(directory, index, &obj_id, file_name.as_deref());
                if !path.exists() {
                    std::fs::create_dir_all(path.parent().unwrap())?;
                    api::attachment_to_file(client, &obj_id, &path)?;
                }
                self.store
                    .set_attachment_path(&obj_id, &path.to_string_lossy())?;
                done += 1;
            }
            self.log(format!("attachments: {done} files"));
            Ok(done)
        })
    }

    /// Identify downloaded attachments, extract text, classify the report type and pull
    /// known fields (offline; run `attachments` first). Files are analysed in parallel.
    pub fn documents(&self, limit: Option<usize>, use_ocr: bool, force: bool) -> Result<i64> {
        self.run("documents", || {
            let mut sql = String::from(
                "SELECT a.obj_id, a.disclosure_index, a.file_name, a.local_path, d.title, d.summary \
                 FROM attachments a LEFT JOIN disclosures d USING (disclosure_index) \
                 LEFT JOIN documents x ON x.obj_id = a.obj_id WHERE a.local_path IS NOT NULL",
            );
            if !force {
                sql += if use_ocr { " AND (x.obj_id IS NULL OR x.needs_ocr = 1)" } else { " AND x.obj_id IS NULL" };
            }
            sql += " ORDER BY d.publish_time DESC";
            if let Some(limit) = limit {
                sql += &format!(" LIMIT {limit}");
            }
            type Job = (String, i64, Option<String>, String, Option<String>, Option<String>);
            let jobs: Vec<Job> = {
                let mut stmt = self.store.conn().prepare(&sql)?;
                let it = stmt.query_map([], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
                })?;
                it.collect::<Result<_, _>>()?
            };
            let mut done = 0i64;
            for chunk in jobs.chunks(PARSE_CHUNK) {
                let results: Vec<_> = chunk
                    .par_iter()
                    .map(|(obj_id, index, file_name, path, title, summary)| {
                        let analysis = std::fs::read(path).map(|content| {
                            kapetl_documents::analyse(
                                &content, file_name.as_deref(), title.as_deref(),
                                summary.as_deref(), use_ocr, 200_000)
                        });
                        (obj_id, *index, path, analysis)
                    })
                    .collect();
                self.store.begin()?;
                for (obj_id, index, path, analysis) in results {
                    match analysis {
                        Ok(a) => {
                            self.store.store_document(obj_id, index, &serde_json::to_value(&a)?)?;
                            done += 1;
                        }
                        Err(e) => self.log(format!("documents: {path}: {e}")),
                    }
                }
                self.store.commit()?;
            }
            self.log(format!("documents: {done} analysed"));
            Ok(done)
        })
    }

    // Financial statements -------------------------------------------------------

    /// Parse every statement XLS in a KAP ZIP (in parallel) and store it.
    pub fn load_statement_archive(
        &self,
        path: &Path,
        source: &str,
        force: bool,
        member_oid: Option<&str>,
    ) -> Result<i64> {
        let archive = StatementArchive::open(path)?;
        let wanted: Vec<_> = archive
            .members()
            .iter()
            .filter(|m| force || !self.store.has_statement(m.index).unwrap_or(false))
            .collect();
        self.store_members(&archive, &wanted, source, member_oid)
    }

    fn store_members(
        &self,
        archive: &StatementArchive,
        wanted: &[&kapetl_parse::ArchiveMember],
        source: &str,
        member_oid: Option<&str>,
    ) -> Result<i64> {
        // Parse chunks on the rayon pool in a helper thread while this thread writes the
        // previous chunk: SQLite stays on one connection and parsing is hidden behind it.
        let started = std::time::Instant::now();
        let mut loaded = 0i64;
        self.store.bulk_load(wanted.len(), || {
            std::thread::scope(|scope| -> Result<()> {
                let (sender, receiver) = std::sync::mpsc::sync_channel(1);
                scope.spawn(move || {
                    for chunk in wanted.chunks(PARSE_CHUNK) {
                        let parsed: Vec<_> =
                            chunk.par_iter().map(|m| (*m, archive.parse(m))).collect();
                        if sender.send(parsed).is_err() {
                            break; // the writer stopped on an error
                        }
                    }
                });
                // Each chunk is one savepoint, the outermost (no `begin`): per-statement savepoints
                // inside a transaction made SQLite journal every touched page (PROFILING.md).
                self.store.commit()?;
                for parsed in receiver {
                    let mut chunk = Vec::with_capacity(parsed.len());
                    for (m, result) in &parsed {
                        match result {
                            Ok(statement) => chunk.push(StatementToStore {
                                disclosure_index: m.index,
                                stock_code: Some(&m.code),
                                year: Some(m.year),
                                period: Some(m.period),
                                parsed: statement,
                            }),
                            // one bad file must not stop a 700-file archive
                            Err(e) => self.log(format!(
                                "statements: {} {} could not be parsed: {e}",
                                m.code, m.index
                            )),
                        }
                    }
                    self.store.store_statements(&chunk, source, member_oid)?;
                    loaded += count(chunk.len());
                    drop(chunk);
                    // Freeing hundreds of thousands of parsed cells takes the writer ~7% of its
                    // time; this thread is the bottleneck, so another one does it.
                    scope.spawn(move || drop(parsed));
                }
                Ok(())
            })
        })?;
        if loaded > 0 {
            self.log(format!(
                "statements: {loaded} parsed and stored in {:.1} s",
                started.elapsed().as_secs_f64()
            ));
        }
        Ok(loaded)
    }

    /// Load a statement ZIP from disk (offline); recorded as a `statements_file` run.
    pub fn load_archive_file(&self, path: &Path, force: bool) -> Result<i64> {
        let source = format!(
            "file:{}",
            path.file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default()
        );
        self.run("statements_file", || {
            self.load_statement_archive(path, &source, force, None)
        })
    }

    /// All companies' statements for one period from the market-wide ZIP.
    pub fn statements_bulk(
        &self,
        year: i64,
        period: i64,
        force: bool,
        keep: Option<&Path>,
    ) -> Result<i64> {
        self.run("statements_bulk", || {
            let client = self.client()?;
            let (y, p) = kap_period(year, period)?;
            if !api::financial_period_exists(client, y, p)? {
                self.log(format!("statements: no archive for {year}/{period}"));
                return Ok(0);
            }
            let file = tempfile::Builder::new()
                .prefix(&format!("kap_{year}_{period}_"))
                .suffix(".zip")
                .tempfile()?;
            let size = api::financial_period_archive(client, y, p, file.path())?;
            self.log(format!(
                "statements: downloaded {year}/{period} ({} KB)",
                size / 1024
            ));
            let loaded = self.load_statement_archive(
                file.path(),
                &format!("bulk:{year}/{period}"),
                force,
                None,
            )?;
            self.store
                .set_state(&format!("statements.bulk.{year}.{period}"), self.today)?;
            if let Some(dir) = keep {
                std::fs::create_dir_all(dir)?;
                let target = dir.join(format!("kap_statements_{year}_{period}.zip"));
                file.persist(&target)
                    .map_err(|e| anyhow!("could not keep archive: {e}"))?;
            }
            self.log(format!("statements {year}/{period}: {loaded} statements"));
            Ok(loaded)
        })
    }

    /// One company's statements for one period.
    pub fn statements_company(
        &self,
        member_oid: &str,
        year: i64,
        period: i64,
        force: bool,
    ) -> Result<i64> {
        self.run("statements_company", || {
            self.statements_company_inner(member_oid, year, period, force)
        })
    }

    fn statements_company_inner(
        &self,
        member_oid: &str,
        year: i64,
        period: i64,
        force: bool,
    ) -> Result<i64> {
        let client = self.client()?;
        let (y, p) = kap_period(year, period)?;
        client.pause(COMPANY_ARCHIVE_PAUSE);
        let file = tempfile::Builder::new()
            .prefix("kap_company_")
            .suffix(".zip")
            .tempfile()?;
        api::financial_report_archive(client, member_oid, y, p, file.path())?;
        match self.load_statement_archive(
            file.path(),
            &format!("company:{member_oid}"),
            force,
            Some(member_oid),
        ) {
            Ok(n) => Ok(n),
            Err(e)
                if e.downcast_ref::<kapetl_parse::ParseError>()
                    .is_some_and(|p| matches!(p, kapetl_parse::ParseError::Zip(_))) =>
            {
                Ok(0)
            }
            Err(e) => Err(e),
        }
    }

    /// Statements for financial-report disclosures that have none stored yet.
    pub fn statements_new(&self, limit: usize) -> Result<i64> {
        self.run("statements_new", || {
            let rows: Vec<(String, i64, String, String)> = {
                let mut stmt = self.store.conn().prepare(
                    "SELECT d.mkk_member_oid, d.year, d.period, MAX(d.publish_time) FROM disclosures d \
                     LEFT JOIN statements s USING (disclosure_index) \
                     WHERE d.disclosure_class = 'FR' AND s.statement_id IS NULL \
                     AND d.mkk_member_oid IS NOT NULL AND d.year IS NOT NULL AND d.fund_type IS NULL \
                     AND d.period IN ('1','2','3','4') \
                     GROUP BY d.mkk_member_oid, d.year, d.period \
                     ORDER BY MAX(d.publish_time) DESC LIMIT ?",
                )?;
                let it = stmt.query_map([count(limit)], |r| {
                    let year: Value = match r.get_ref(1)? {
                        rusqlite::types::ValueRef::Integer(n) => json!(n),
                        rusqlite::types::ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                        _ => Value::Null,
                    };
                    Ok((
                        r.get::<_, String>(0)?,
                        year.as_i64().or_else(|| year.as_str().and_then(|s| s.parse().ok())).unwrap_or(0),
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    ))
                })?;
                it.collect::<Result<_, _>>()?
            };
            let mut loaded = 0i64;
            for (member_oid, year, period, latest) in rows {
                let key = format!("statements.tried.{member_oid}.{year}.{period}");
                if self.store.get_state(&key)?.as_deref() == Some(latest.as_str()) {
                    continue; // already tried; the archive did not contain this disclosure
                }
                let period: i64 = period.parse().unwrap_or(0);
                match self.statements_company_inner(&member_oid, year, period, false) {
                    Ok(n) => loaded += n,
                    Err(e) if is_blocked(&e) => {
                        self.log("statements: KAP is limiting requests; stopped here. Run the same command later to continue.");
                        break;
                    }
                    Err(e) if e.downcast_ref::<KapError>().is_some() => {
                        self.log(format!("statements: {member_oid} {year}/{period} skipped: {e}"));
                        continue;
                    }
                    Err(e) => return Err(e),
                }
                self.store.set_state(&key, &latest)?;
            }
            self.log(format!("statements: {loaded} new statements"));
            Ok(loaded)
        })
    }

    /// Selected statement items for many companies via the compareItems XLSX.
    pub fn items(
        &self,
        years: &[i64],
        periods: &[i64],
        item_ids: Option<Vec<String>>,
        sector: &str,
        member_oids: Option<&[String]>,
        batch: usize,
    ) -> Result<i64> {
        self.run("items", || {
            let client = self.client()?;
            let mut labels: HashMap<String, String> = self
                .store
                .query("SELECT item_id, label FROM statement_items WHERE sector = ?", &[&sector])?
                .into_iter()
                .filter_map(|r| Some((r.get("label")?.as_str()?.to_string(), r.get("item_id")?.as_str()?.to_string())))
                .collect();
            if labels.is_empty() {
                let rows = rows_of(api::statement_items(client, sector)?);
                self.store.upsert_statement_items(&rows, sector)?;
                labels = rows
                    .iter()
                    .filter_map(|r| Some((r.get("websiteLabel")?.as_str()?.to_string(), r.get("itemId")?.as_str()?.to_string())))
                    .collect();
            }
            let item_ids: Vec<String> = item_ids.unwrap_or_else(|| labels.values().cloned().collect());
            let members = match member_oids {
                Some(oids) if !oids.is_empty() => {
                    let sql = format!(
                        "SELECT mkk_member_oid, title FROM companies WHERE mkk_member_oid IN ({})",
                        vec!["?"; oids.len()].join(","));
                    let params: Vec<&dyn rusqlite::ToSql> = oids.iter().map(|o| o as &dyn rusqlite::ToSql).collect();
                    self.store.query(&sql, &params)?
                }
                _ => self.store.query(
                    "SELECT mkk_member_oid, title FROM companies WHERE member_type = 'IGS' AND state = 'A' ORDER BY stock_code",
                    &[])?,
            };
            if members.is_empty() {
                bail!(KapError::new("No companies are loaded. Run the reference job first."));
            }
            let pairs: Vec<(String, String)> = members
                .iter()
                .map(|m| {
                    (m["mkk_member_oid"].as_str().unwrap_or_default().to_string(),
                     m["title"].as_str().unwrap_or_default().to_string())
                })
                .collect();
            let titles: HashMap<String, String> = pairs.iter().map(|(o, t)| (t.clone(), o.clone())).collect();
            let years32 = years
                .iter()
                .map(|&y| kap_year(y))
                .collect::<Result<Vec<i32>>>()?;
            let periods32 = periods
                .iter()
                .map(|&p| kap_period_number(p))
                .collect::<Result<Vec<u32>>>()?;
            let mut total = 0i64;
            let batch = batch.max(1);
            for (n, group) in pairs.chunks(batch).enumerate() {
                let refs: Vec<(&str, &str)> = group.iter().map(|(o, t)| (o.as_str(), t.as_str())).collect();
                for ids in item_ids.chunks(40) {
                    let content = api::statement_item_export(
                        client, &refs, &years32, &periods32, &str_list(ids), sector, "IGS")?;
                    let records = parse_item_export(&content, Some(&labels))?;
                    total += count(self.store.upsert_item_values(&records, sector, &titles)?);
                }
                self.log(format!("items: {}/{} companies", (n * batch + group.len()), pairs.len()));
            }
            Ok(total)
        })
    }

    // Calendars ------------------------------------------------------------------

    /// Expected filings (filing windows) for companies and funds.
    pub fn expected(&self, start: Option<Date>, end: Option<Date>, funds: bool) -> Result<i64> {
        self.run("expected", || {
            let client = self.client()?;
            let start = start.unwrap_or(self.today);
            let end = end.unwrap_or(start + 30.days());
            let mut total = 0usize;
            for member_type in api::MEMBER_TYPES {
                // several types in one request return nothing
                let types = [member_type];
                let rows = rows_of(api::expected_company(
                    client,
                    start,
                    end,
                    &ExpectedCompany {
                        member_types: &types,
                        ..Default::default()
                    },
                )?);
                total += self.store.upsert_expected(&rows, "company")?;
            }
            if funds {
                let rows = rows_of(api::expected_fund(
                    client,
                    start,
                    end,
                    &ExpectedFund {
                        fund_types: &api::FUND_TYPES,
                        ..Default::default()
                    },
                )?);
                total += self.store.upsert_expected(&rows, "fund")?;
            }
            self.log(format!("expected {start}..{end}: {total}"));
            Ok(count(total))
        })
    }

    /// Corporate action calendar for (year, month) pairs; default this and next month.
    pub fn ca(&self, months: Option<Vec<(i32, u32)>>) -> Result<i64> {
        let months = months.unwrap_or_else(|| {
            let first = self.today.first_of_month();
            let next = first + 1.month();
            [first, next]
                .map(|d| (i32::from(d.year()), u32::from(d.month().unsigned_abs())))
                .to_vec()
        });
        self.run("ca", || {
            let client = self.client()?;
            let mut total = 0usize;
            for (year, month) in &months {
                total += self
                    .store
                    .upsert_ca(&rows_of(api::ca_calendar(client, *year, *month)?))?;
            }
            self.log(format!("ca: {total} events"));
            Ok(count(total))
        })
    }

    // Offline database -----------------------------------------------------------

    /// Create or extend an offline database. Safe to stop and run again: finished market
    /// archives and covered disclosure dates are skipped.
    #[allow(
        clippy::too_many_arguments,
        reason = "mirrors the command's options one to one"
    )]
    pub fn build(
        &self,
        since: Date,
        years: &[i64],
        periods: &[i64],
        funds: bool,
        details_limit: usize,
        force: bool,
        keep: Option<&Path>,
    ) -> Result<Value> {
        let to_load = years
            .iter()
            .flat_map(|y| periods.iter().map(move |p| (*y, *p)))
            .filter(|(y, p)| period_end(*y, *p) <= self.today)
            .count();
        let days = i64::from((self.today - since).get_days()) + 1;
        self.log(format!(
            "build: about {} disclosure requests per stream, up to {to_load} market archives (~25 MB each) \
             and ~50 reference requests. Requests are paced; interrupt any time and run again to resume.",
            days / 91 + 1));
        let mut summary = serde_json::Map::new();
        summary.insert(
            "reference".into(),
            json!(if force {
                self.reference()?
            } else {
                self.reference_if_stale()?
            }),
        );
        let mut disclosures = 0;
        for name in if funds {
            &["companies", "funds"][..]
        } else {
            &["companies"][..]
        } {
            if let Some(covered) = self.date_state(&format!("disclosures.{name}.from"))? {
                if since < covered {
                    // fill the older gap, then continue from the watermark below
                    disclosures += self.run("disclosures", || {
                        self.stream(name, since, covered - 1.days(), DisclosureScan::Backfill)
                    })?;
                }
            }
        }
        let start = if self
            .store
            .get_state("disclosures.companies.until")?
            .is_some()
        {
            None
        } else {
            Some(since)
        };
        disclosures += self.disclosures(start, None, funds, 30)?;
        summary.insert("disclosures".into(), json!(disclosures));
        let mut loaded = 0;
        for &year in years {
            for &period in periods {
                if period_end(year, period) > self.today {
                    continue;
                }
                if !force
                    && self
                        .store
                        .get_state(&format!("statements.bulk.{year}.{period}"))?
                        .is_some()
                {
                    continue;
                }
                loaded += self.statements_bulk(year, period, force, keep)?;
            }
        }
        summary.insert(
            "statements".into(),
            json!(loaded + self.statements_new(200)?),
        );
        if details_limit > 0 {
            summary.insert(
                "details".into(),
                json!(self.details(&DetailFilter {
                    limit: Some(details_limit),
                    since: Some(since),
                    ..Default::default()
                })?),
            );
        }
        summary.insert("expected".into(), json!(self.expected(None, None, funds)?));
        summary.insert("ca".into(), json!(self.ca(None)?));
        let summary = Value::Object(summary);
        self.log(format!("build: {summary}"));
        Ok(summary)
    }

    /// The incremental daily job.
    /// The part of [`Pipeline::update`] a read command depends on, so that `--refresh` reads
    /// current data. Incremental like `update`: only what is newer than the stored watermarks.
    pub fn refresh(&self, what: Refresh) -> Result<Value> {
        let details = || {
            self.details(&DetailFilter {
                limit: Some(500),
                since: Some(self.today - (OVERLAP_DAYS + 7).days()),
                ..Default::default()
            })
        };
        let summary = match what {
            Refresh::Names => json!({"reference": self.reference_if_stale()?}),
            Refresh::Statements => json!({
                "reference": self.reference_if_stale()?,
                "disclosures": self.disclosures(None, None, false, 30)?,
                "statements": self.statements_new(50)?,
            }),
            Refresh::Disclosures => json!({
                "reference": self.reference_if_stale()?,
                "disclosures": self.disclosures(None, None, true, 30)?,
            }),
            Refresh::Texts => json!({
                "disclosures": self.disclosures(None, None, true, 30)?,
                "details": details()?,
            }),
            // a named calendar resolves the company through the reference lists
            Refresh::Calendar => json!({
                "reference": self.reference_if_stale()?,
                "expected": self.expected(None, None, true)?,
                "ca": self.ca(None)?,
            }),
        };
        self.log(format!("refresh: {summary}"));
        Ok(summary)
    }

    pub fn update(
        &self,
        details_limit: usize,
        statements_limit: usize,
        funds: bool,
    ) -> Result<Value> {
        let summary = json!({
            "reference": self.reference_if_stale()?,
            "disclosures": self.disclosures(None, None, funds, 30)?,
            "details": self.details(&DetailFilter {
                limit: Some(details_limit),
                since: Some(self.today - (OVERLAP_DAYS + 7).days()),
                ..Default::default() })?,
            "statements": self.statements_new(statements_limit)?,
            "expected": self.expected(None, None, funds)?,
            "ca": self.ca(None)?,
        });
        self.log(format!("update: {summary}"));
        Ok(summary)
    }
}

/// `<dir>/<disclosure_index>/<obj_id[:8]>_<safe file name>`.
pub fn attachment_path(
    directory: &Path,
    index: i64,
    obj_id: &str,
    file_name: Option<&str>,
) -> PathBuf {
    let raw = file_name.unwrap_or(obj_id);
    let safe: String = raw
        .chars()
        .map(|c| {
            if "<>:\"/\\|?*".contains(c) || (c as u32) < 0x20 {
                '_'
            } else {
                c
            }
        })
        .collect();
    let safe = safe.trim_matches(|c| c == ' ' || c == '.');
    let safe = if safe.is_empty() { obj_id } else { safe };
    let prefix: String = obj_id.chars().take(8).collect();
    directory
        .join(index.to_string())
        .join(format!("{prefix}_{safe}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_errors_get_a_hint() {
        let blocked = KapError {
            message: "KAP returned HTTP 429 for x.".into(),
            status: Some(429),
            blocked: true,
        };
        assert!(hint(&anyhow::Error::new(blocked).context("details"))
            .unwrap()
            .contains("finished parts are kept"));
        let offline = KapError::new("Could not reach KAP for x: io: refused");
        assert!(hint(&offline.into())
            .unwrap()
            .contains("internet connection"));
        let locked = rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(5), None);
        assert!(hint(&anyhow::Error::new(locked).context("status"))
            .unwrap()
            .contains("--db"));
        assert_eq!(
            hint(&KapError::new("Disclosure 5 was not found.").into()),
            None
        );
        assert_eq!(hint(&anyhow!("No company matches 'x'.")), None);
    }

    #[test]
    fn attachment_names_are_safe() {
        let p = attachment_path(Path::new("d"), 5, "abcdef1234", Some("a/b:c?.pdf"));
        assert_eq!(p, Path::new("d").join("5").join("abcdef12_a_b_c_.pdf"));
        let p = attachment_path(Path::new("d"), 5, "abcdef1234", Some(" .. "));
        assert!(p.ends_with("abcdef12_abcdef1234"));
    }

    #[test]
    fn period_ends() {
        assert_eq!(period_end(2025, 4), jiff::civil::date(2025, 12, 31));
        assert_eq!(period_end(2025, 1), jiff::civil::date(2025, 3, 31));
    }
}
