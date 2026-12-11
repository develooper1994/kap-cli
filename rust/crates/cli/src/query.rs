//! Versioned local contract, separate from legacy reads and writable ETL initialization.

use std::fmt;
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use clap::Subcommand;
use jiff::civil::Date;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::read::BILDIRIM_URL;

pub(crate) const DATASET: &str = "disclosures";
const MAX_DAYS: i64 = 3_660;
const MAX_ROWS: usize = 1_000;
const DATASET_PATH: &str = "/v1/datasets/disclosures";

#[derive(Subcommand)]
pub(crate) enum Dataset {
    /// Read disclosure headers for one BIST symbol and an inclusive local date range
    Disclosures {
        #[arg(long)]
        symbol: String,
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
        #[arg(long, value_parser = ["json"], default_value = "json")]
        format: String,
    },
}

impl Dataset {
    pub(crate) fn read(&self, path: &Path) -> Result<Value, LocalError> {
        match self {
            Self::Disclosures {
                symbol, from, to, ..
            } => Query::new(symbol, from, to)?.read(path),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum LocalError {
    Input,
    NotFound,
    Method,
    MissingArchive,
    Archive,
    RowLimit,
}

impl LocalError {
    fn problem(self) -> (u16, &'static str, &'static str, Option<&'static str>) {
        match self {
            Self::Input => (
                400,
                "Bad Request",
                "invalid_query",
                Some("Invalid dataset query or date range"),
            ),
            Self::NotFound => (404, "Not Found", "not_found", None),
            Self::Method => (405, "Method Not Allowed", "method_not_allowed", None),
            Self::MissingArchive => (
                503,
                "Service Unavailable",
                "archive_missing",
                Some("Local archive not found; initialize it with the update command"),
            ),
            Self::Archive => (
                500,
                "Internal Server Error",
                "archive_error",
                Some("Local archive could not be used"),
            ),
            Self::RowLimit => (
                422,
                "Unprocessable Content",
                "row_limit",
                Some("Too many rows; narrow the date range"),
            ),
        }
    }
}

impl fmt::Display for LocalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (_, title, code, detail) = self.problem();
        write!(f, "{code}: {}", detail.unwrap_or(title))
    }
}

impl std::error::Error for LocalError {}

impl From<rusqlite::Error> for LocalError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Archive
    }
}

struct Query<'a> {
    symbol: String,
    from: &'a str,
    to: &'a str,
}

impl<'a> Query<'a> {
    fn new(symbol: &str, from: &'a str, to: &'a str) -> Result<Self, LocalError> {
        if !(1..=16).contains(&symbol.len())
            || !symbol
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(LocalError::Input);
        }
        date_range(from, to)?;
        Ok(Self {
            symbol: symbol.to_ascii_uppercase(),
            from,
            to,
        })
    }

    fn from_pairs(pairs: impl Iterator<Item = (&'a str, &'a str)>) -> Result<Self, LocalError> {
        let (mut symbol, mut from, mut to) = (None, None, None);
        for (key, value) in pairs {
            let slot = match key {
                "symbol" => &mut symbol,
                "from" => &mut from,
                "to" => &mut to,
                _ => return Err(LocalError::Input),
            };
            if slot.replace(value).is_some() {
                return Err(LocalError::Input);
            }
        }
        Self::new(
            symbol.ok_or(LocalError::Input)?,
            from.ok_or(LocalError::Input)?,
            to.ok_or(LocalError::Input)?,
        )
    }

    fn read(&self, path: &Path) -> Result<Value, LocalError> {
        let conn = reader(path)?;
        let mut stmt = conn.prepare(DISCLOSURE_QUERY)?;
        let mut result = stmt.query(params![
            self.symbol,
            self.from,
            self.to,
            i64::try_from(MAX_ROWS + 1).unwrap_or(i64::MAX)
        ])?;
        let mut rows = Vec::new();
        while let Some(row) = result.next()? {
            if rows.len() == MAX_ROWS {
                return Err(LocalError::RowLimit);
            }
            let index: i64 = row.get(0)?;
            rows.push(json!({
                "disclosure_index": index,
                "time": row.get::<_, String>(1)?,
                "code": row.get::<_, Option<String>>(2)?,
                "company": row.get::<_, Option<String>>(3)?,
                "title": row.get::<_, Option<String>>(4)?,
                "summary": row.get::<_, Option<String>>(5)?,
                "link": format!("{BILDIRIM_URL}{index}"),
            }));
        }
        Ok(json!({
            "api_version": "v1",
            "dataset": DATASET,
            "source": "local",
            "query": { "symbol": self.symbol, "from": self.from, "to": self.to },
            "coverage": { "state": "unknown" },
            "rows": rows,
        }))
    }
}

// Match the authoritative MKK identity used by news; a disclosure's display code can be
// different or absent. Its stored publish time is already Turkish wall time.
const DISCLOSURE_QUERY: &str =
    "SELECT d.disclosure_index, d.publish_time, d.stock_code, d.company_title, d.title, d.summary
     FROM disclosures AS d
     WHERE d.mkk_member_oid IN (SELECT mkk_member_oid FROM companies WHERE stock_code = ?1)
       AND d.publish_time >= ?2 AND substr(d.publish_time, 1, 10) <= ?3
     ORDER BY d.publish_time, d.disclosure_index LIMIT ?4";

fn reader(path: &Path) -> Result<Connection, LocalError> {
    match std::fs::metadata(path) {
        Ok(info) if info.is_file() => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(LocalError::MissingArchive),
        _ => return Err(LocalError::Archive),
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_secs(2))?;
    Ok(conn)
}

pub(crate) fn check_schema(conn: &Connection) -> Result<(), LocalError> {
    // Preparing the real query checks the disclosure schema without scanning rows.
    conn.prepare(DISCLOSURE_QUERY)?;
    Ok(())
}

pub(crate) fn status(path: &Path) -> Result<Value, LocalError> {
    let conn = reader(path)?;
    // Schema detection and evidence lookup must use the same read-only snapshot.
    let tx = conn.unchecked_transaction()?;
    check_schema(&tx)?;
    let last_run = read_last_run(&tx)?;
    tx.commit()?;
    Ok(json!({
        "api_version": "v1",
        "dataset": DATASET,
        "source": "local",
        "coverage_days": null,
        "last_run": last_run,
    }))
}

fn read_last_run(conn: &Connection) -> Result<Value, LocalError> {
    let object: Option<String> = conn
        .query_row(
            "SELECT type FROM sqlite_schema WHERE name = 'local_ingestion_last_run'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    match object.as_deref() {
        None => return Ok(Value::Null),
        Some("table") => {}
        _ => return Err(LocalError::Archive),
    }
    let mut stmt =
        conn.prepare("SELECT outcome, at_utc FROM local_ingestion_last_run WHERE dataset = ?1")?;
    let mut matches = stmt.query([DATASET])?;
    let Some(row) = matches.next()? else {
        return Ok(Value::Null);
    };
    let outcome: String = row.get(0)?;
    let at_utc: String = row.get(1)?;
    let stamp: jiff::Timestamp = at_utc.parse().map_err(|_| LocalError::Archive)?;
    if !matches!(outcome.as_str(), "current" | "updated")
        || at_utc != stamp.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
        || matches.next()?.is_some()
    {
        return Err(LocalError::Archive);
    }
    Ok(json!({"outcome": outcome, "at_utc": at_utc}))
}

pub(crate) fn date_range(from: &str, to: &str) -> Result<(Date, Date), LocalError> {
    let (from, to) = (date(from)?, date(to)?);
    let days = from.duration_until(to).as_secs() / 86_400 + 1;
    if !(1..=MAX_DAYS).contains(&days) {
        return Err(LocalError::Input);
    }
    Ok((from, to))
}

fn date(text: &str) -> Result<Date, LocalError> {
    if text.len() != 10
        || !text.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
        || text.starts_with("0000")
    {
        return Err(LocalError::Input);
    }
    Date::strptime("%Y-%m-%d", text).map_err(|_| LocalError::Input)
}

pub(crate) fn capabilities() -> Value {
    json!({
        "product": "kap",
        "api_version": "v1",
        "read_source": "local",
        "datasets": [DATASET],
        "operations": ["getCapabilities", "queryDisclosures", "getStatus"],
    })
}

fn route(method: &Method, uri: &str, db: &Path) -> Result<Value, LocalError> {
    let (path, raw) = uri.split_once('?').unwrap_or((uri, ""));
    if path != DATASET_PATH && !matches!(uri, "/v1/capabilities" | "/v1/status") {
        return Err(LocalError::NotFound);
    }
    if *method != Method::Get {
        return Err(LocalError::Method);
    }
    match uri {
        "/v1/capabilities" => return Ok(capabilities()),
        "/v1/status" => return status(db),
        _ => {}
    }
    // The canonical alphabet and ISO dates fit into unescaped URL parameters exactly.
    let pairs = raw
        .split('&')
        .map(|part| part.split_once('=').unwrap_or(("", "")));
    Query::from_pairs(pairs)?.read(db)
}

fn answer(request: Request, db: &Path) -> Result<()> {
    let (status, content_type, body) = match route(request.method(), request.url(), db) {
        Ok(body) => (200, "application/json", body),
        Err(error) => {
            let (status, title, code, detail) = error.problem();
            let mut body =
                json!({"type": "about:blank", "title": title, "status": status, "code": code});
            if let Some(detail) = detail {
                body["detail"] = json!(detail);
            }
            (status, "application/problem+json", body)
        }
    };
    let mut response = Response::from_data(serde_json::to_vec(&body)?)
        .with_status_code(status)
        .with_header(Header::from_bytes("Content-Type", content_type).expect("static header"));
    if status == 405 {
        response = response.with_header(Header::from_bytes("Allow", "GET").expect("static header"));
    }
    request.respond(response)?;
    Ok(())
}

pub(crate) fn serve_local(db: &Path, address: &str) -> Result<()> {
    let socket: SocketAddr = address.parse().context("expected a loopback IP and port")?;
    ensure!(
        socket.ip().is_loopback(),
        "--local requires a loopback address"
    );
    let server = Server::http(socket).map_err(|e| anyhow::anyhow!("cannot listen: {e}"))?;
    let address = server.server_addr().to_ip().context("expected IP socket")?;
    {
        let mut out = io::stdout().lock();
        writeln!(out, "LISTENING http://{address}")?;
        out.flush()?;
    }
    for request in server.incoming_requests() {
        if let Err(error) = answer(request, db) {
            eprintln!("response failed: {error}");
        }
    }
    Ok(())
}
