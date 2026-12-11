//! The command line, `kapetl [--db FILE] <command>`: browserless ETL for public KAP data into SQLite.
//!
//! Companies, funds, indices, sectors, periods and statement items are given by code or name
//! (`ASELS`, `aselsan`, `"BIST 30"`, `yıllık`, `"Toplam Varlıklar"`); KAP ids are never needed.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Result};
use clap::{Args, CommandFactory, Parser, Subcommand};
use serde_json::{json, Value};

use crate::output::{write_rows, Format, Row};
use crate::pipeline::{self, parse_date, AttachmentFilter, DetailFilter, Pipeline};
use crate::read::{self, list, member_oids, Selection};
use crate::{check, fetch, query, serve, sync};
use kapetl_net::{api, KapClient, Lang};
use kapetl_store::{names, Store};

#[derive(Parser)]
#[command(
    name = "kapetl",
    version,
    about = "Browserless ETL for public KAP data into an offline SQLite database."
)]
struct Cli {
    /// SQLite file [default: $KAPETL_DB, else <data dir>/kapetl/kap.sqlite]
    #[arg(long, global = true)]
    db: Option<PathBuf>,
    #[arg(long, global = true, default_value = "tr", value_parser = ["tr", "en"])]
    lang: String,
    /// Minimum seconds between requests
    #[arg(long, global = true, default_value_t = 0.5)]
    interval: f64,
    /// No progress on stderr
    #[arg(long, global = true)]
    quiet: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Args, Clone, Default)]
struct Select {
    /// Stock codes or names, comma separated
    #[arg(long, alias = "stock")]
    company: Option<String>,
    /// Index name, e.g. "BIST 30"
    #[arg(long)]
    index: Option<String>,
    /// Sector name, e.g. "İmalat"
    #[arg(long)]
    sector: Option<String>,
    /// Market name, e.g. "Yıldız Pazar"
    #[arg(long)]
    market: Option<String>,
    /// "işlem gören" (traded) or "işlem görmeyen" (not traded)
    #[arg(long)]
    listing: Option<String>,
}

impl Select {
    fn selection(&self) -> Selection {
        Selection {
            company: self.company.clone(),
            index: self.index.clone(),
            sector: self.sector.clone(),
            market: self.market.clone(),
            listing: self.listing.clone(),
        }
    }
}

#[derive(Args, Clone)]
struct Out {
    #[arg(long, value_enum, default_value = "table")]
    format: Format,
}

/// `--refresh` on the read commands.
#[derive(Args, Clone)]
struct RefreshArg {
    /// First fetch from KAP what is newer than the stored data (network), then read
    #[arg(long)]
    refresh: bool,
}

#[derive(Args, Clone)]
struct OutJson {
    #[arg(long, value_enum, default_value = "json")]
    format: Format,
}

#[derive(Subcommand)]
enum Command {
    /// List implemented v1 capabilities as JSON without opening a database
    Capabilities {
        #[arg(long, value_parser = ["json"], default_value = "json")]
        format: String,
    },
    /// Query a typed dataset in the local SQLite archive
    Query {
        #[command(subcommand)]
        dataset: query::Dataset,
    },
    /// Create or extend the offline database (resumable)
    Build {
        /// First disclosure date, YYYY-MM-DD [default: Jan 1 two years back]
        #[arg(long)]
        since: Option<String>,
        /// Statement years: 2020-2026 or "son 3" [default: from --since]
        #[arg(long)]
        years: Option<String>,
        /// 3 aylık, 6 aylık, 9 aylık, yıllık (or 1-4, q1-q4), a range (1-3), a list (3 aylık,yıllık) or tümü
        #[arg(long, default_value = "tümü")]
        periods: String,
        /// Also load the text of the newest N disclosures
        #[arg(long, default_value_t = 0)]
        details: usize,
        #[arg(long)]
        no_funds: bool,
        /// Reload finished parts
        #[arg(long)]
        force: bool,
        /// Folder to keep the downloaded market archives
        #[arg(long)]
        keep: Option<PathBuf>,
    },
    /// Bring the database up to date (daily run)
    #[command(alias = "run", args_conflicts_with_subcommands = true)]
    Update {
        #[arg(long, default_value_t = 500)]
        details: usize,
        /// Most companies to fetch new statements for
        #[arg(long, default_value_t = 50)]
        statements: usize,
        #[arg(long)]
        no_funds: bool,
        #[command(subcommand)]
        dataset: Option<sync::UpdateDataset>,
    },
    /// Backfill an explicit range in a local dataset
    Backfill {
        #[command(subcommand)]
        dataset: sync::BackfillDataset,
    },
    /// Create an empty database
    Init,
    /// What is loaded, watermarks and recent runs
    Status {
        /// Read only the v1 disclosure archive status without initialization
        #[arg(long)]
        local: bool,
        #[arg(long, requires = "local", value_parser = ["json"])]
        format: Option<String>,
    },
    /// Print the database schema
    Schema,
    /// Where each table's data comes from
    Sources(Out),
    /// Companies, funds, indices, sectors, markets, subjects
    Reference,
    /// Disclosure list (continues from the watermark)
    Disclosures {
        #[arg(long)]
        since: Option<String>,
        #[arg(long)]
        until: Option<String>,
        /// First run: how many days back
        #[arg(long, default_value_t = 30)]
        days: i64,
        #[arg(long)]
        no_funds: bool,
    },
    /// Disclosure text and attachment lists
    Details {
        #[command(flatten)]
        select: Select,
        /// 0 for no limit
        #[arg(long, default_value_t = 200)]
        limit: usize,
        /// finansal rapor, özel durum, düzenleyici kurum, diğer, hak kullanımı
        #[arg(long = "class")]
        class: Option<String>,
        #[arg(long)]
        since: Option<String>,
    },
    /// Download attachment files of loaded disclosures (recorded in the database)
    Attachments {
        #[arg(long, default_value = "kap_files")]
        dir: PathBuf,
        /// e.g. pdf,xlsx
        #[arg(long)]
        ext: Option<String>,
        #[arg(long, default_value_t = 100)]
        limit: usize,
        #[arg(long)]
        since: Option<String>,
        #[arg(long = "class")]
        class: Option<String>,
    },
    /// Analyse downloaded attachments (offline)
    Documents {
        #[arg(long, default_value_t = 100)]
        limit: usize,
        /// OCR scanned PDFs and images (needs tesseract and pdftoppm)
        #[arg(long)]
        ocr: bool,
        #[arg(long)]
        force: bool,
    },
    /// Full financial statements
    Statements {
        #[command(flatten)]
        select: Select,
        /// 2025, 2023-2025 or "son 3"
        #[arg(long)]
        year: Option<String>,
        /// 3 aylık, 6 aylık, 9 aylık, yıllık (or 1-4, q1-q4), a range (1-3), a list (3 aylık,yıllık) or tümü
        #[arg(long, default_value = "tümü")]
        period: String,
        /// Only filings without stored statements
        #[arg(long)]
        new: bool,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        keep: Option<PathBuf>,
        /// Load a statement ZIP already on disk (from fetch or --keep) instead of downloading
        #[arg(long, conflicts_with_all = ["new", "year"])]
        archive: Option<PathBuf>,
    },
    /// Chosen statement items for many companies
    Items {
        #[command(flatten)]
        select: Select,
        #[arg(long)]
        year: String,
        /// 3 aylık, 6 aylık, 9 aylık, yıllık (or 1-4, q1-q4), a range (1-3), a list (3 aylık,yıllık) or tümü
        #[arg(long, default_value = "yıllık")]
        period: String,
        /// Item names or ids, e.g. "Toplam Varlıklar,Hasılat"
        #[arg(long)]
        item: Option<String>,
        /// Statement template (any letter case)
        #[arg(long, default_value = "GENERAL", value_parser = ["GENERAL", "FINANCE", "INSURANCE"], ignore_case = true)]
        template: String,
        #[arg(long, default_value_t = 25)]
        batch: usize,
    },
    /// Load expected filings
    Expected {
        #[arg(long)]
        since: Option<String>,
        #[arg(long)]
        until: Option<String>,
        #[arg(long)]
        no_funds: bool,
    },
    /// Load the corporate action calendar
    Ca {
        #[arg(long)]
        year: Option<i32>,
        /// 12 or 1-12
        #[arg(long)]
        month: Option<String>,
    },
    /// Save KAP files as they are, without parsing (for your own parsers)
    Fetch {
        /// pdf (disclosure as PDF), attachments, statements (one company) or market (all companies)
        #[arg(value_parser = ["pdf", "attachments", "statements", "market"])]
        what: String,
        /// Disclosure numbers for pdf/attachments (or a KAP link)
        targets: Vec<String>,
        #[command(flatten)]
        select: Select,
        #[arg(long)]
        year: Option<String>,
        /// 3 aylık, 6 aylık, 9 aylık, yıllık (or 1-4, q1-q4), a range (1-3), a list (3 aylık,yıllık) or tümü
        #[arg(long, default_value = "yıllık")]
        period: String,
        #[arg(long, default_value = "kap_files")]
        dir: PathBuf,
        #[command(flatten)]
        out: Out,
    },
    /// Newest disclosures live from KAP (also stored in the database)
    Latest {
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Do not store them
        #[arg(long)]
        no_store: bool,
        #[command(flatten)]
        out: Out,
    },
    /// Read-only JSON HTTP API over the database (for code and notebooks)
    Serve {
        #[arg(long, default_value = "127.0.0.1:8765")]
        address: String,
        /// Allow /latest, which asks KAP live
        #[arg(long)]
        live: bool,
        /// Serve only the versioned local contract, without archive initialization
        #[arg(long, conflicts_with = "live")]
        local: bool,
        /// Override the loopback port in local mode (0 selects an available port)
        #[arg(long, requires = "local", conflicts_with = "address")]
        port: Option<u16>,
    },
    /// Find companies, funds, indices, sectors or items by name
    Find {
        text: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[command(flatten)]
        refresh: RefreshArg,
        #[command(flatten)]
        out: Out,
    },
    /// Summary of one company
    Company {
        /// Stock code or name
        name: String,
        #[command(flatten)]
        refresh: RefreshArg,
        #[command(flatten)]
        out: OutJson,
    },
    /// A company's statement lines
    Financials {
        name: String,
        /// Default: latest loaded
        #[arg(long)]
        year: Option<String>,
        /// 3 aylık, 6 aylık, 9 aylık or yıllık (default: latest)
        #[arg(long)]
        period: Option<String>,
        /// bilanço, gelir, kapsamlı, nakit, özkaynak, nazım or tümü
        #[arg(long, default_value = "bilanço,gelir")]
        table: String,
        /// Include empty rows
        #[arg(long)]
        all_rows: bool,
        #[command(flatten)]
        refresh: RefreshArg,
        #[command(flatten)]
        out: Out,
    },
    /// Loaded disclosures, newest first, optionally for a company
    News {
        name: Option<String>,
        #[arg(long, default_value_t = 7)]
        days: i64,
        #[arg(long = "class")]
        class: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: i64,
        #[command(flatten)]
        refresh: RefreshArg,
        #[command(flatten)]
        out: Out,
    },
    /// Expected filings and corporate actions ahead
    Calendar {
        name: Option<String>,
        #[arg(long, default_value_t = 30)]
        days: i64,
        #[command(flatten)]
        refresh: RefreshArg,
        #[command(flatten)]
        out: Out,
    },
    /// Verify that the KAP calls still work (site changes)
    Check {
        /// Also compare API paths in the site's scripts with the known list (new paths fail the check)
        #[arg(long)]
        bundle: bool,
        #[command(flatten)]
        out: Out,
    },
    /// Read-only SQL query
    Sql {
        query: String,
        #[command(flatten)]
        out: OutJson,
    },
    /// Full-text search in loaded disclosure text
    Search {
        text: String,
        #[arg(long, default_value_t = 20)]
        limit: i64,
        #[command(flatten)]
        refresh: RefreshArg,
        #[command(flatten)]
        out: Out,
    },
}

impl Command {
    fn online(&self) -> bool {
        !matches!(
            self,
            Command::Capabilities { .. }
                | Command::Query { .. }
                | Command::Init
                | Command::Status { .. }
                | Command::Schema
                | Command::Sources(_)
                | Command::Documents { .. }
                | Command::Find { .. }
                | Command::Company { .. }
                | Command::Financials { .. }
                | Command::News { .. }
                | Command::Calendar { .. }
                | Command::Statements {
                    archive: Some(_),
                    ..
                }
                | Command::Sql { .. }
                | Command::Search { .. }
        ) && !matches!(self, Command::Serve { live: false, .. })
            || self.refresh().is_some()
    }

    /// What `--refresh` brings up to date before this read command runs.
    fn refresh(&self) -> Option<pipeline::Refresh> {
        use pipeline::Refresh as R;
        let (flag, what) = match self {
            Command::Find { refresh, .. } => (refresh, R::Names),
            Command::Company { refresh, .. } | Command::Financials { refresh, .. } => {
                (refresh, R::Statements)
            }
            Command::News { refresh, .. } => (refresh, R::Disclosures),
            Command::Search { refresh, .. } => (refresh, R::Texts),
            Command::Calendar { refresh, .. } => (refresh, R::Calendar),
            _ => return None,
        };
        flag.refresh.then_some(what)
    }
}

fn opt_date(text: &Option<String>) -> Result<Option<jiff::civil::Date>> {
    text.as_deref().map(parse_date).transpose()
}

fn limit(n: usize) -> Option<usize> {
    (n > 0).then_some(n)
}

fn class(text: &Option<String>) -> Result<Option<String>> {
    Ok(text
        .as_deref()
        .map(names::disclosure_class)
        .transpose()?
        .flatten()
        .map(str::to_string))
}

fn print_rows(rows: &[Row], format: Format) -> io::Result<()> {
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    write_rows(&mut out, rows, format)?;
    out.flush()
}

fn print_json(value: &Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, value)?;
    writeln!(out)
}

/// Disclosure numbers from "1234", "1234,5678" or KAP links.
fn disclosure_numbers(targets: &[String]) -> Result<Vec<i64>> {
    let digits = regex::Regex::new(r"(\d{4,})\D*$").unwrap();
    let mut out = Vec::new();
    for t in targets.iter().flat_map(|t| list(Some(t))) {
        match digits.captures(&t).and_then(|c| c[1].parse().ok()) {
            Some(n) => out.push(n),
            None => bail!("'{t}' is not a disclosure number or KAP link."),
        }
    }
    if out.is_empty() {
        bail!("give one or more disclosure numbers or KAP links.");
    }
    Ok(out)
}

/// The command-line definition (commands, options, defaults), e.g. for documentation and for
/// the test that keeps the command line stable.
pub fn command() -> clap::Command {
    Cli::command()
}

/// Run the command line with `args` (the first item is the program name) and return the
/// process exit code: 0 ok, 1 error, 2 usage error or failed `check`.
pub fn main_from<I, T>(args: I) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(error) => {
            let _ = error.print();
            return if error.use_stderr() { 2 } else { 0 };
        }
    };
    match run(cli) {
        Ok(code) => code,
        Err(error) => {
            if error.chain().any(|e| {
                e.downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
            }) {
                return 0; // output piped into head or similar
            }
            eprintln!("error: {error:#}");
            if let Some(hint) = pipeline::hint(&error) {
                eprintln!("{hint}");
            }
            1
        }
    }
}

fn run(cli: Cli) -> Result<u8> {
    if matches!(cli.command, Command::Capabilities { .. }) {
        print_json(&crate::CAPABILITIES.to_json())?;
        return Ok(0);
    }
    // Validate canonical write selectors before opening or creating an archive or client.
    let write = match &cli.command {
        Command::Update {
            dataset: Some(sync::UpdateDataset::Disclosures),
            ..
        } => Some(sync::Request::update()?),
        Command::Backfill {
            dataset: sync::BackfillDataset::Disclosures { from, to },
        } => Some(sync::Request::backfill(from, to)?),
        _ => None,
    };
    let db = cli.db.clone().unwrap_or_else(crate::default_db_path);
    if let Some(request) = write {
        let result = request.run(&db, || {
            KapClient::builder()
                .lang(cli.lang.parse().unwrap_or(Lang::Tr))
                .min_interval(Duration::from_secs_f64(cli.interval.max(0.0)))
                .build()
        })?;
        if let Some(error) = &result.error {
            eprintln!("error: {error:#}");
            if let Some(hint) = pipeline::hint(error) {
                eprintln!("{hint}");
            }
        }
        print_json(&result.receipt())?;
        return Ok(u8::from(result.error.is_some()));
    }
    if matches!(cli.command, Command::Status { local: true, .. }) {
        print_json(&query::status(&db)?)?;
        return Ok(0);
    }
    if let Command::Query { dataset } = &cli.command {
        print_json(&dataset.read(&db)?)?;
        return Ok(0);
    }
    if let Command::Serve {
        address,
        local: true,
        port,
        ..
    } = &cli.command
    {
        let address = port
            .map(|port| format!("127.0.0.1:{port}"))
            .unwrap_or_else(|| address.clone());
        query::serve_local(&db, &address)?;
        return Ok(0);
    }
    if let Command::Sql { query, out } = &cli.command {
        print_rows(&read::sql_readonly(&db, query)?, out.format)?;
        return Ok(0);
    }
    if let Some(parent) = db.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let store = Store::open(&db)?;
    let client = cli.command.online().then(|| {
        KapClient::builder()
            .lang(cli.lang.parse().unwrap_or(Lang::Tr))
            .min_interval(Duration::from_secs_f64(cli.interval.max(0.0)))
            .build()
    });
    let log: pipeline::Log = if cli.quiet {
        Box::new(|_| {})
    } else {
        pipeline::stderr_log()
    };
    let p = Pipeline::new(&store, client.as_ref(), log);
    dispatch(cli.command, &db, &store, &p)
}

fn dispatch(command: Command, db: &Path, store: &Store, p: &Pipeline) -> Result<u8> {
    let today = p.today;
    if let Some(what) = command.refresh() {
        p.refresh(what)?;
    }
    match command {
        Command::Init => println!("{} ready", db.display()),
        Command::Status { local: false, .. } => print_json(&read::status(store, db)?)?,
        Command::Schema => {
            let mut stmt = store.conn().prepare(
                "SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' \
                 AND name NOT LIKE 'disclosure_search_%' ORDER BY type DESC, name",
            )?;
            let mut out = io::stdout().lock();
            for sql in stmt.query_map([], |r| r.get::<_, String>(0))? {
                writeln!(out, "{};\n", sql?)?;
            }
        }
        Command::Sources(out) => print_rows(&read::sources(store)?, out.format)?,
        Command::Build {
            since,
            years,
            periods,
            details,
            no_funds,
            force,
            keep,
        } => {
            let since = match since {
                Some(s) => parse_date(&s)?,
                None => jiff::civil::date(today.year() - 2, 1, 1),
            };
            let years = match years {
                Some(y) => names::years(&y, Some(today))?,
                None => (i64::from(since.year())..=i64::from(today.year())).collect(),
            };
            let summary = p.build(
                since,
                &years,
                &names::periods(&periods)?,
                !no_funds,
                details,
                force,
                keep.as_deref(),
            )?;
            println!("{summary}");
        }
        Command::Update {
            details,
            statements,
            no_funds,
            dataset: None,
        } => {
            println!("{}", p.update(details, statements, !no_funds)?);
        }
        Command::Reference => {
            p.reference()?;
        }
        Command::Disclosures {
            since,
            until,
            days,
            no_funds,
        } => {
            p.disclosures(opt_date(&since)?, opt_date(&until)?, !no_funds, days)?;
        }
        Command::Details {
            select,
            limit: n,
            class: c,
            since,
        } => {
            let chosen = select.selection().resolve(store)?;
            p.details(&DetailFilter {
                limit: limit(n),
                disclosure_class: class(&c)?,
                since: opt_date(&since)?,
                member_oids: member_oids(&chosen),
            })?;
        }
        Command::Attachments {
            dir,
            ext,
            limit: n,
            since,
            class: c,
        } => {
            p.attachments(
                &dir,
                &AttachmentFilter {
                    extensions: list(ext.as_deref()),
                    limit: limit(n),
                    since: opt_date(&since)?,
                    disclosure_class: class(&c)?,
                },
            )?;
        }
        Command::Documents {
            limit: n,
            ocr,
            force,
        } => {
            p.documents(limit(n), ocr, force)?;
        }
        Command::Statements {
            select,
            year,
            period,
            new,
            limit: n,
            force,
            keep,
            archive,
        } => {
            if let Some(path) = archive {
                let n = p.load_archive_file(&path, force)?;
                eprintln!("statements: {n} loaded from {}", path.display());
                return Ok(0);
            }
            if new {
                p.statements_new(n)?;
                return Ok(0);
            }
            let Some(year) = year else {
                bail!("--year is required unless --new is given.")
            };
            let chosen = select.selection().resolve(store)?;
            for y in names::years(&year, Some(today))? {
                for period in names::periods(&period)? {
                    match &chosen {
                        Some(rows) => {
                            for row in rows {
                                let oid = row["mkk_member_oid"].as_str().unwrap_or_default();
                                p.statements_company(oid, y, period, force)?;
                            }
                        }
                        None => {
                            p.statements_bulk(y, period, force, keep.as_deref())?;
                        }
                    }
                }
            }
        }
        Command::Items {
            select,
            year,
            period,
            item,
            template,
            batch,
        } => {
            let template = template.to_uppercase();
            let chosen = select.selection().resolve(store)?;
            let item_ids = match &item {
                Some(text) => {
                    let terms = list(Some(text));
                    let refs: Vec<&str> = terms.iter().map(String::as_str).collect();
                    Some(names::items(store, &refs, &template)?)
                }
                None => None,
            };
            p.items(
                &names::years(&year, Some(today))?,
                &names::periods(&period)?,
                item_ids,
                &template,
                member_oids(&chosen).as_deref(),
                batch,
            )?;
        }
        Command::Expected {
            since,
            until,
            no_funds,
        } => {
            p.expected(opt_date(&since)?, opt_date(&until)?, !no_funds)?;
        }
        Command::Ca { year, month } => {
            let year = year.unwrap_or(i32::from(today.year()));
            let months = month
                .map(|m| names::years(&m, Some(today))) // same range syntax: 12 or 1-12
                .transpose()?
                .map(|ms| {
                    ms.into_iter()
                        .map(|m| match u32::try_from(m) {
                            Ok(m @ 1..=12) => Ok((year, m)),
                            _ => bail!("Bad month '{m}'. Give a month such as 12 or 1-12."),
                        })
                        .collect::<Result<Vec<_>>>()
                })
                .transpose()?;
            p.ca(months)?;
        }
        Command::Fetch {
            what,
            targets,
            select,
            year,
            period,
            dir,
            out,
        } => {
            let client = p.client()?;
            let mut rows = Vec::new();
            match what.as_str() {
                "pdf" => {
                    for n in disclosure_numbers(&targets)? {
                        rows.push(fetch::disclosure_pdf(client, n, &dir)?);
                    }
                }
                "attachments" => {
                    for n in disclosure_numbers(&targets)? {
                        rows.extend(fetch::disclosure_attachments(client, n, &dir)?);
                    }
                }
                _ => {
                    let Some(year) = year else {
                        bail!("--year is required for {what}.")
                    };
                    let years = names::years(&year, Some(today))?;
                    let periods = names::periods(&period)?;
                    let mut select = select;
                    if what == "statements" && select.company.is_none() && !targets.is_empty() {
                        select.company = Some(targets.join(","));
                    }
                    let chosen = if what == "statements" {
                        match select.selection().resolve(store)? {
                            Some(rows) => rows,
                            None => bail!("name the companies: fetch statements ASELS --year 2025"),
                        }
                    } else {
                        Vec::new()
                    };
                    for &y in &years {
                        for &period in &periods {
                            let (y32, p32) = pipeline::kap_period(y, period)?;
                            if api::period_end(y32, p32).is_some_and(|end| end > today) {
                                continue;
                            }
                            if what == "market" {
                                rows.push(fetch::market_statements(client, y, period, &dir)?);
                            }
                            for row in &chosen {
                                let oid = row["mkk_member_oid"].as_str().unwrap_or_default();
                                let label = row["stock_code"]
                                    .as_str()
                                    .filter(|s| !s.is_empty())
                                    .or(row["title"].as_str())
                                    .unwrap_or(oid)
                                    .replace(", ", "-");
                                rows.push(fetch::company_statements(
                                    client, oid, &label, y, period, &dir,
                                )?);
                            }
                        }
                    }
                }
            }
            print_rows(&rows, out.format)?;
        }
        Command::Latest {
            limit: n,
            no_store,
            out,
        } => {
            let rows = read::latest_live(p.client()?, (!no_store).then_some(store), n)?;
            print_rows(&rows, out.format)?;
        }
        Command::Serve { address, live, .. } => {
            serve::serve(
                store,
                db,
                &address,
                if live { Some(p.client()?) } else { None },
                true,
            )?;
        }
        Command::Find {
            text,
            limit: n,
            out,
            ..
        } => print_rows(&read::find(store, &text, n)?, out.format)?,
        Command::Company { name, out, .. } => {
            print_rows(&[read::company_summary(store, &name)?], out.format)?
        }
        Command::Financials {
            name,
            year,
            period,
            table,
            all_rows,
            out,
            ..
        } => {
            let (heading, rows) = read::financials(
                store,
                &name,
                year.as_deref(),
                period.as_deref(),
                &table,
                all_rows,
            )?;
            eprintln!("{heading}");
            print_rows(&rows, out.format)?;
        }
        Command::News {
            name,
            days,
            class: c,
            limit: n,
            out,
            ..
        } => {
            print_rows(
                &read::news(store, name.as_deref(), days, c.as_deref(), n, today)?,
                out.format,
            )?;
        }
        Command::Calendar {
            name, days, out, ..
        } => {
            print_rows(
                &read::calendar(store, name.as_deref(), days, today)?,
                out.format,
            )?;
        }
        Command::Check { bundle, out } => {
            let client = p.client()?;
            let results: Vec<Row> = check::contract_checks(client, today)
                .into_iter()
                .filter_map(|v| v.as_object().cloned())
                .collect();
            print_rows(&results, out.format)?;
            let mut ok = results
                .iter()
                .all(|r| r.get("status") == Some(&json!("ok")));
            if bundle {
                let diff = check::bundle_diff(client);
                print_json(&diff)?;
                ok &= check::bundle_is_known(&diff);
            }
            return Ok(if ok { 0 } else { 2 });
        }
        Command::Search {
            text,
            limit: n,
            out,
            ..
        } => print_rows(&read::search(store, &text, n)?, out.format)?,
        Command::Capabilities { .. }
        | Command::Update {
            dataset: Some(_), ..
        }
        | Command::Backfill { .. }
        | Command::Query { .. }
        | Command::Sql { .. }
        | Command::Status { local: true, .. } => {
            unreachable!("handled before the store is opened")
        }
    }
    Ok(0)
}
