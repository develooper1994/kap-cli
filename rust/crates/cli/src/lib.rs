//! kapetl as a library: the ETL jobs ([`pipeline`]), offline queries ([`read`]), site-change
//! checks ([`check`]), download-only helpers ([`fetch`]) and the JSON API ([`serve`]).
//!
//! The building blocks are re-exported so one dependency is enough for code that drives
//! KAP directly: [`net`] (HTTP client and one function per endpoint), [`parse`], [`store`]
//! (SQLite and name resolution) and [`documents`] (attachment analysis).
//!
//! This Rust API may change in any release; the stable interfaces are the command line, the
//! database schema and the Python API (README, "Kararlılık").

pub mod check;
pub mod cli;
pub mod fetch;
pub mod output;
pub mod pipeline;
mod query;
pub mod read;
pub mod serve;
mod sync;

pub use kapetl_documents as documents;
pub use kapetl_net as net;
pub use kapetl_parse as parse;
pub use kapetl_store as store;
pub use kapetl_types as types;

use std::path::PathBuf;

pub(crate) struct Capabilities {
    product: &'static str,
    api_version: &'static str,
    read_source: &'static str,
    datasets: &'static [&'static str],
    operations: &'static [&'static str],
}

impl Capabilities {
    pub(crate) fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "product": self.product,
            "api_version": self.api_version,
            "read_source": self.read_source,
            "datasets": self.datasets,
            "operations": self.operations,
        })
    }
}

pub(crate) const CAPABILITIES: Capabilities = Capabilities {
    product: "kap",
    api_version: "v1",
    read_source: "local",
    datasets: &[],
    operations: &["getCapabilities"],
};

/// `$KAPETL_DB` if set, else `<platform data dir>/kapetl/kap.sqlite`
/// (e.g. `%APPDATA%\kapetl\kap.sqlite`, `~/.local/share/kapetl/kap.sqlite`).
pub fn default_db_path() -> PathBuf {
    if let Some(path) = std::env::var_os("KAPETL_DB").filter(|v| !v.is_empty()) {
        return PathBuf::from(path);
    }
    dirs::data_dir()
        .map(|d| d.join("kapetl").join("kap.sqlite"))
        .unwrap_or_else(|| PathBuf::from("kap.sqlite"))
}
