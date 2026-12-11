//! Python module `kapetl._kapetl`, re-exported by the `kapetl` package.
//!
//! Everything runs in Rust; results come back as plain Python lists and dicts.

use std::path::PathBuf;
use std::time::Duration;

use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use serde_json::Value;

use kapetl::pipeline::{self, DetailFilter, Pipeline, Refresh};
use kapetl::read;
use kapetl_net::KapClient;
use kapetl_store::{names, Store};

create_exception!(
    _kapetl,
    KapError,
    PyException,
    "A KAP request, a name lookup or a query failed."
);
create_exception!(
    _kapetl,
    BlockedError,
    KapError,
    "KAP is limiting requests (WAF / HTTP 429); wait and retry."
);

fn err(error: anyhow::Error) -> PyErr {
    let mut message = format!("{error:#}");
    if let Some(hint) = pipeline::hint(&error) {
        message = format!("{message} {hint}");
    }
    if pipeline::is_blocked(&error) {
        BlockedError::new_err(message)
    } else {
        KapError::new_err(message)
    }
}

fn to_py<'py, T: serde::Serialize + ?Sized>(
    py: Python<'py>,
    value: &T,
) -> PyResult<Bound<'py, PyAny>> {
    pythonize::pythonize(py, value).map_err(|e| KapError::new_err(e.to_string()))
}

/// An offline KAP database (SQLite). Reading needs no network; `update`, `build` and
/// `reference` call KAP politely (paced, one request at a time).
#[pyclass(unsendable, module = "kapetl")]
struct Database {
    store: Store,
    path: PathBuf,
    /// Where detached jobs reopen the database: `path` made absolute when the database was
    /// opened, so a later change of the working directory does not move it; `None` in memory.
    job_path: Option<PathBuf>,
    interval: f64,
    lang: String,
}

impl Database {
    /// `refresh=True` on a read method: fetch what the read needs from KAP first (network).
    fn refresh(&self, py: Python<'_>, refresh: bool, what: Refresh) -> PyResult<()> {
        if refresh {
            self.detached(py, true, false, |p| p.refresh(what))?;
        }
        Ok(())
    }

    /// Run a long job without holding the GIL, so other Python threads keep running. The job
    /// gets its own connection to the same file (and a KAP client when `online`). An in-memory
    /// database cannot be reopened, so there the job runs on this connection with the GIL held.
    fn detached<T: Send>(
        &self,
        py: Python<'_>,
        online: bool,
        verbose: bool,
        job: impl FnOnce(&Pipeline) -> anyhow::Result<T> + Send,
    ) -> PyResult<T> {
        let (interval, lang) = (self.interval, self.lang.clone());
        let Some(path) = self.job_path.clone() else {
            let client = online.then(|| client(interval, &lang));
            return job(&Pipeline::new(
                &self.store,
                client.as_ref(),
                Self::quiet(verbose),
            ))
            .map_err(err);
        };
        py.detach(move || {
            let store = Store::open(&path)?;
            let client = online.then(|| client(interval, &lang));
            job(&Pipeline::new(
                &store,
                client.as_ref(),
                Self::quiet(verbose),
            ))
        })
        .map_err(err)
    }

    fn quiet(verbose: bool) -> pipeline::Log {
        if verbose {
            pipeline::stderr_log()
        } else {
            Box::new(|_| {})
        }
    }
}

#[pymethods]
impl Database {
    /// Open or create a database. `path` defaults to `$KAPETL_DB` or the platform data
    /// directory; `interval` is the minimum pause between KAP requests in seconds.
    #[new]
    #[pyo3(signature = (path=None, interval=0.5, lang="tr"))]
    fn new(path: Option<PathBuf>, interval: f64, lang: &str) -> PyResult<Self> {
        let path = path.unwrap_or_else(kapetl::default_db_path);
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| KapError::new_err(e.to_string()))?;
        }
        let store = Store::open(&path).map_err(err)?;
        let in_memory = path.as_os_str().is_empty() || path.as_os_str() == ":memory:";
        let job_path = if in_memory {
            None
        } else {
            Some(std::path::absolute(&path).map_err(|e| KapError::new_err(e.to_string()))?)
        };
        Ok(Database {
            store,
            path,
            job_path,
            interval,
            lang: lang.to_string(),
        })
    }

    /// The SQLite file.
    #[getter]
    fn path(&self) -> String {
        self.path.display().to_string()
    }

    fn __repr__(&self) -> String {
        format!("kapetl.Database({:?})", self.path.display().to_string())
    }

    /// Read-only SQL; rows as dicts.
    fn query<'py>(&self, py: Python<'py>, sql: &str) -> PyResult<Bound<'py, PyAny>> {
        to_py(py, &read::sql_readonly(&self.path, sql).map_err(err)?)
    }

    /// What is loaded: counts, watermarks, recent runs.
    fn status<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        to_py(py, &read::status(&self.store, &self.path).map_err(err)?)
    }

    /// Where each table's data comes from.
    fn sources<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        to_py(py, &read::sources(&self.store).map_err(err)?)
    }

    /// Companies, funds, indices, sectors and items whose code or name fits `text`.
    #[pyo3(signature = (text, limit=20, refresh=false))]
    fn find<'py>(
        &self,
        py: Python<'py>,
        text: &str,
        limit: usize,
        refresh: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.refresh(py, refresh, Refresh::Names)?;
        to_py(py, &read::find(&self.store, text, limit).map_err(err)?)
    }

    /// One company's summary by code or name ("ASELS", "aselsan").
    #[pyo3(signature = (name, refresh=false))]
    fn company<'py>(
        &self,
        py: Python<'py>,
        name: &str,
        refresh: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.refresh(py, refresh, Refresh::Statements)?;
        to_py(py, &read::company_summary(&self.store, name).map_err(err)?)
    }

    /// Statement lines of a company: {"statement": heading, "rows": [...]}.
    #[pyo3(signature = (name, year=None, period=None, table="bilanço,gelir", all_rows=false, refresh=false))]
    #[allow(
        clippy::too_many_arguments,
        reason = "mirrors the Python keyword arguments one to one"
    )]
    fn financials<'py>(
        &self,
        py: Python<'py>,
        name: &str,
        year: Option<&str>,
        period: Option<&str>,
        table: &str,
        all_rows: bool,
        refresh: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.refresh(py, refresh, Refresh::Statements)?;
        let (heading, rows) =
            read::financials(&self.store, name, year, period, table, all_rows).map_err(err)?;
        to_py(py, &serde_json::json!({"statement": heading, "rows": rows}))
    }

    /// Loaded disclosures, newest first.
    #[pyo3(signature = (name=None, days=7, disclosure_class=None, limit=50, refresh=false))]
    fn news<'py>(
        &self,
        py: Python<'py>,
        name: Option<&str>,
        days: i64,
        disclosure_class: Option<&str>,
        limit: i64,
        refresh: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.refresh(py, refresh, Refresh::Disclosures)?;
        let rows = read::news(
            &self.store,
            name,
            days,
            disclosure_class,
            limit,
            pipeline::today(),
        )
        .map_err(err)?;
        to_py(py, &rows)
    }

    /// Expected filings and corporate actions in the next `days` days.
    #[pyo3(signature = (name=None, days=30, refresh=false))]
    fn calendar<'py>(
        &self,
        py: Python<'py>,
        name: Option<&str>,
        days: i64,
        refresh: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.refresh(py, refresh, Refresh::Calendar)?;
        to_py(
            py,
            &read::calendar(&self.store, name, days, pipeline::today()).map_err(err)?,
        )
    }

    /// Full-text search (FTS5) in loaded disclosure text.
    #[pyo3(signature = (text, limit=20, refresh=false))]
    fn search<'py>(
        &self,
        py: Python<'py>,
        text: &str,
        limit: i64,
        refresh: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.refresh(py, refresh, Refresh::Texts)?;
        to_py(py, &read::search(&self.store, text, limit).map_err(err)?)
    }

    /// Newest disclosures live from KAP (also stored).
    #[pyo3(signature = (limit=50))]
    fn latest<'py>(&self, py: Python<'py>, limit: usize) -> PyResult<Bound<'py, PyAny>> {
        let rows = self.detached(py, true, false, |p| {
            read::latest_live(p.client()?, Some(p.store), limit)
        })?;
        to_py(py, &rows)
    }

    /// Load a statement ZIP from disk (offline); returns the number of statements.
    #[pyo3(signature = (path, force=false, verbose=false))]
    fn load_archive(
        &self,
        py: Python<'_>,
        path: PathBuf,
        force: bool,
        verbose: bool,
    ) -> PyResult<i64> {
        self.detached(py, false, verbose, |p| p.load_archive_file(&path, force))
    }

    /// Companies, funds, groups, sectors, subjects (network).
    #[pyo3(signature = (verbose=false))]
    fn reference(&self, py: Python<'_>, verbose: bool) -> PyResult<i64> {
        self.detached(py, true, verbose, |p| p.reference())
    }

    /// The daily incremental run (network). Returns a summary dict.
    #[pyo3(signature = (details=500, statements=50, funds=true, verbose=false))]
    fn update<'py>(
        &self,
        py: Python<'py>,
        details: usize,
        statements: usize,
        funds: bool,
        verbose: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let summary = self.detached(py, true, verbose, |p| p.update(details, statements, funds))?;
        to_py(py, &summary)
    }

    /// Create or extend the offline database (network, resumable).
    #[pyo3(signature = (since=None, years=None, periods="tümü", funds=true, details=0, force=false, verbose=true))]
    #[allow(
        clippy::too_many_arguments,
        reason = "mirrors the Python keyword arguments one to one"
    )]
    fn build<'py>(
        &self,
        py: Python<'py>,
        since: Option<&str>,
        years: Option<&str>,
        periods: &str,
        funds: bool,
        details: usize,
        force: bool,
        verbose: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let today = pipeline::today();
        let since = match since {
            Some(s) => pipeline::parse_date(s).map_err(err)?,
            None => jiff::civil::date(today.year() - 2, 1, 1),
        };
        let years: Vec<i64> = match years {
            Some(y) => names::years(y, Some(today)).map_err(|e| err(e.into()))?,
            None => (i64::from(since.year())..=i64::from(today.year())).collect(),
        };
        let periods = names::periods(periods).map_err(|e| err(e.into()))?;
        let summary = self.detached(py, true, verbose, |p| {
            p.build(since, &years, &periods, funds, details, force, None)
        })?;
        to_py(py, &summary)
    }

    /// Disclosure text and attachment lists for loaded disclosures (network).
    #[pyo3(signature = (limit=200, since=None, verbose=false))]
    fn details(
        &self,
        py: Python<'_>,
        limit: usize,
        since: Option<&str>,
        verbose: bool,
    ) -> PyResult<i64> {
        let since = since.map(pipeline::parse_date).transpose().map_err(err)?;
        self.detached(py, true, verbose, |p| {
            p.details(&DetailFilter {
                limit: (limit > 0).then_some(limit),
                since,
                ..Default::default()
            })
        })
    }
}

fn client(interval: f64, lang: &str) -> KapClient {
    KapClient::builder()
        .lang(lang.parse().unwrap_or_default())
        .min_interval(Duration::from_secs_f64(interval.max(0.0)))
        .build()
}

/// Parse one statement file (the XLS that KAP serves, really HTML) into
/// {"meta": {...}, "rows": [...]}.
#[pyfunction]
fn parse_statement<'py>(
    py: Python<'py>,
    content: &Bound<'py, PyBytes>,
) -> PyResult<Bound<'py, PyAny>> {
    to_py(py, &kapetl_parse::parse_statement(content.as_bytes()))
}

/// Identify a downloaded attachment, extract its text, classify the report type and pull
/// known fields. `ocr` needs tesseract and pdftoppm on PATH.
#[pyfunction]
#[pyo3(signature = (content, file_name=None, title=None, subject=None, ocr=false, max_chars=200_000))]
fn analyse_document<'py>(
    py: Python<'py>,
    content: &Bound<'py, PyBytes>,
    file_name: Option<&str>,
    title: Option<&str>,
    subject: Option<&str>,
    ocr: bool,
    max_chars: usize,
) -> PyResult<Bound<'py, PyAny>> {
    let analysis = kapetl_documents::analyse(
        content.as_bytes(),
        file_name,
        title,
        subject,
        ocr,
        max_chars,
    );
    to_py(py, &analysis)
}

/// Turkish-aware folding used for name matching ("Türk Hava" -> "turk hava").
#[pyfunction]
fn fold(text: &str) -> String {
    names::fold(text)
}

/// `$KAPETL_DB` or `<data dir>/kapetl/kap.sqlite`.
#[pyfunction]
fn default_db_path() -> String {
    kapetl::default_db_path().display().to_string()
}

/// Run the command line, e.g. `cli(["kapetl", "status"])`; returns the exit code.
#[pyfunction]
fn cli(args: Vec<String>) -> u8 {
    kapetl::cli::main_from(args)
}

/// Where each table's data comes from, without opening a database.
#[pyfunction]
fn api_reference<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let value: Value = serde_json::from_str(kapetl::check::API_REFERENCE)
        .map_err(|e| KapError::new_err(e.to_string()))?;
    to_py(py, &value)
}

#[pymodule]
fn _kapetl(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("KapError", m.py().get_type::<KapError>())?;
    m.add("BlockedError", m.py().get_type::<BlockedError>())?;
    m.add_class::<Database>()?;
    m.add_function(wrap_pyfunction!(parse_statement, m)?)?;
    m.add_function(wrap_pyfunction!(analyse_document, m)?)?;
    m.add_function(wrap_pyfunction!(fold, m)?)?;
    m.add_function(wrap_pyfunction!(default_db_path, m)?)?;
    m.add_function(wrap_pyfunction!(cli, m)?)?;
    m.add_function(wrap_pyfunction!(api_reference, m)?)?;
    Ok(())
}
