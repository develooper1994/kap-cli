//! Parsers for KAP files (port of `kapetl/parse.py`): statement XLS (HTML), compareItems and
//! group-list XLSX, ZIP archives of statements, dates, numbers, sector tree and search pages.
//!
//! Errors are reported with the [`ParseError`] enum (`thiserror`). All functions are
//! thread-safe (regexes are compiled once) so callers can run them under rayon.
//!
//! Part of [kapetl](https://github.com/develooper1994/kap-cli). Its Rust API serves the `kapetl`
//! command and Python package and may change in any release; the stable interfaces are the
//! command line, the database schema and the Python API (README, "Kararlılık").

mod archive;
mod misc;
mod statement;
mod text;
mod xlsx;

use std::io::Read;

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

/// Largest decompressed ZIP member accepted (XLSX parts, statement files). Real ones are a
/// few MB; the cap stops decompression bombs.
pub const MAX_MEMBER: u64 = 256 << 20;

/// Read one ZIP member of `declared` (header) size, at most `limit` bytes. The declared size
/// only sizes the first allocation, and only up to 16 MiB: it comes from the file and may
/// be anything.
pub(crate) fn read_member(
    reader: impl Read,
    declared: u64,
    limit: u64,
) -> Result<Vec<u8>, ParseError> {
    let mut out = Vec::with_capacity(declared.min(limit).min(16 << 20) as usize);
    reader.take(limit.saturating_add(1)).read_to_end(&mut out)?;
    if out.len() as u64 > limit {
        return Err(ParseError::Value(format!(
            "ZIP member larger than {} MiB",
            limit >> 20
        )));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_member_ignores_the_declared_size_and_caps_the_data() {
        // a header may claim any size; it used to go straight into Vec::with_capacity
        assert_eq!(read_member(&b"abc"[..], u64::MAX, 10).unwrap(), b"abc");
        assert_eq!(read_member(&b"abc"[..], 0, 3).unwrap(), b"abc");
        assert!(matches!(
            read_member(&b"abcd"[..], 4, 3),
            Err(ParseError::Value(_))
        ));
    }
}
