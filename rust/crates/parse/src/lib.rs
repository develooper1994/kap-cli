//! Parsers for KAP files (port of `kapetl/parse.py`): statement XLS (HTML), compareItems and
//! group-list XLSX, ZIP archives of statements, dates, numbers, sector tree and search pages.
//!
//! Errors are reported with the [`ParseError`] enum (`thiserror`). All functions are
//! thread-safe (regexes are compiled once) so callers can run them under rayon.

mod archive;
mod misc;
mod statement;
mod text;
mod xlsx;

pub use archive::{
    iter_statement_archive, read_statement_archive, zip_name, ArchiveEntry, ArchiveMember,
    StatementArchive,
};
pub use misc::{parse_search_page, parse_sector_tree, SearchPage};
pub use statement::{parse_statement, parse_statement_str, statement_kind};
pub use text::{kap_datetime, scale_of, tr_number};
pub use xlsx::{parse_group_list, parse_item_export, read_xlsx_rows};

/// Errors of the parsers.
#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    /// I/O error while reading an archive file.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// Broken ZIP container.
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    /// Broken XML inside an XLSX file.
    #[error("xml error: {0}")]
    Xml(String),
    /// XML with a DOCTYPE/ENTITY declaration is refused (entity expansion attacks).
    #[error("XML with a DTD is not accepted.")]
    Dtd,
    /// A required part of the XLSX is missing.
    #[error("missing part: {0}")]
    Missing(&'static str),
    /// A cell or value could not be converted (Python raised ValueError).
    #[error("bad value: {0}")]
    Value(String),
}
